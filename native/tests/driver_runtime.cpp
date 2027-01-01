// No SteamVR install, global registration, live tracking, or display required.
// The mock exercises the provider with a dedicated test mapping. The GPU mode
// additionally opens Direct Mode swap textures on a second D3D11 device.
#include "provider.h"
#include <filesystem>
#include <fstream>
#include <string_view>

namespace pvr {
struct HeadsetFixture {
    static Headset& activateInputs(vr::ITrackedDeviceServerDriver* device) {
        auto& hmd=*static_cast<Headset*>(device);
        hmd.index=vr::k_unTrackedDeviceIndex_Hmd;
        hmd.startInputs(vr::VRProperties()->TrackedDeviceToPropertyContainer(hmd.index));
        return hmd;
    }
    static PublishedPose current(Headset& hmd) { return hmd.latest(); }
    static bool systemLayer(Headset& hmd,bool compositor) {
        return hmd.direct.standaloneSystem(compositor);
    }
};
} // namespace pvr

namespace {
using namespace vr;
using pvr::ComPtr;
static bool testAmf=false;
static_assert(pvr::hardwareBackend(0x1002)==pvr::Backend::Amf &&
              pvr::hardwareBackend(0x10de)==pvr::Backend::Nvenc &&
              pvr::hardwareBackend(0x8086)==pvr::Backend::Auto);

void require(bool ok, const char* what) {
    if (!ok) throw std::runtime_error(what);
}

template<class Predicate>
void waitUntil(Predicate ready, const char* what) {
    const auto start=GetTickCount64();
    while (!ready()) {
        require(GetTickCount64()-start<5000,what);
        Sleep(1);
    }
}

#include "driver_host.h"

struct Mapping {
    const std::wstring name=L"Local\\PSVRP_Pro_HMD_Test_"+std::to_wstring(GetCurrentProcessId());
    HANDLE handle{};
    pvr1::Layout* slot{};
    explicit Mapping(pvr1::VideoConfig config) {
        handle=CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,pvr1::mapping_size,name.c_str());
        require(handle && GetLastError()!=ERROR_ALREADY_EXISTS,"test mapping");
        auto *p=MapViewOfFile(handle,FILE_MAP_WRITE,0,0,pvr1::mapping_size);
        require(p!=nullptr,"map view");
        slot=::new(p) pvr1::Layout;
        auto &h=slot->header;
        h.fps=90; h.mbps=config.aadt()?600:100; h.mode=1; h.foveation=2; h.binding=11; h.tan_half=1.15f;
        slot->profile=pvr1::profile;
        slot->video=config;
        pvr1::Atomic(h.magic).store(pvr1::magic);
    }
    ~Mapping() {
        UnmapViewOfFile(slot);
        CloseHandle(handle);
    }
    void gaze(uint32_t id, float yaw, bool stale=false) {
        auto& gaze=slot->header.gaze;
        auto seq=pvr1::Atomic(gaze[0]);
        const auto before=seq.load();
        seq.store(before+1);
        const std::array<uint32_t,7> words{
            GetTickCount()-(stale?200u:0u),id,id?0x12u:0u,0u,
            std::bit_cast<uint32_t>(yaw),0u,std::bit_cast<uint32_t>(std::sqrt(1.f-yaw*yaw))
        };
        for (size_t i=0;i<words.size();++i) pvr1::Atomic(gaze[i+1]).store(words[i]);
        seq.store(before+2);
    }
    void pose(uint32_t id,float x,float yaw=0) {
        auto &h=slot->header;
        pvr1::Pose p{GetTickCount64(),id,{x,1.5f,-.125f,0,yaw,0,std::sqrt(1.f-yaw*yaw),.064f}};
        if (!id) p={};
        auto seq=pvr1::Atomic(h.pose_seq);
        const auto odd=seq.load()|1u;
        seq.store(odd);
        const auto words=std::bit_cast<std::array<uint32_t,12>>(p);
        for (unsigned i=0; i<12; ++i) pvr1::Atomic(h.pose_words[i]).store(words[i]);
        seq.store(odd+1);
    }
};

void checkBeamWidth() {
    struct Settings : Host {
        float value=.85f;
        unsigned removed=0;
        float GetFloat(const char* section,const char* key,EVRSettingsError*) override {
            require(!strcmp(section,"dashboard") && !strcmp(key,"laserRayWidthScale"),"wrong laser preference");
            return value;
        }
        void SetFloat(const char*,const char*,float v,EVRSettingsError*) override { value=v; }
        void RemoveKeyInSection(const char*,const char*,EVRSettingsError*) override { ++removed; value=1; }
    } settings;
    pvr::BeamWidth width;
    require(width.start(settings,false)==.85f && !settings.value,"startup suppression");
    width.restore(settings);
    require(settings.value==.85f && !settings.removed,"custom width lost");
    settings.value=1;
    width.start(settings,true);
    width.restore(settings);
    width.restore(settings);
    require(settings.value==1 && settings.removed==1,"default must stay implicit");
    width.start(settings,true);
    settings.value=.7f;
    width.restore(settings);
    require(settings.value==.7f && settings.removed==1,"concurrent width change lost");
    settings.value=0;
    require(width.start(settings,false)==1 && !width.pending,"existing zero must survive");
}

struct HandHost final : Host {
    pvr::HandController *hands[2]{};
    DriverPose_t palms[2]{};
    unsigned ranges[2][2]{};
    bool buttons[7]{};
    float axes[5]{};
    bool roles[2]{};
    HmdMatrix34_t laser{},leftLaser{},offset[3]{};

    bool GetBool(const char* section,const char* key,EVRSettingsError*) override {
        return !strcmp(section,"driver_psvrp_pro") && !strcmp(key,"hands");
    }
    bool TrackedDeviceAdded(const char* serial,ETrackedDeviceClass type,ITrackedDeviceServerDriver* dev) override {
        if (type==TrackedDeviceClass_HMD) return Host::TrackedDeviceAdded(serial,type,dev);
        const int side=hands[0]?1:0;
        require(hmd && type==TrackedDeviceClass_Controller && dev && !hands[side],"unexpected hand device");
        require(!strcmp(serial,side?"PSVRP-PRO-RIGHT-1":"PSVRP-PRO-LEFT-1"),"hand serial");
        hands[side]=static_cast<pvr::HandController*>(dev);
        return true;
    }
    void TrackedDevicePoseUpdated(uint32_t id,const DriverPose_t& poseIn,uint32_t size) override {
        if (!id) return Host::TrackedDevicePoseUpdated(id,poseIn,size);
        require(id>=1 && id<=2 && size==sizeof(poseIn),"hand pose ABI");
        palms[id-1]=poseIn;
    }
    ETrackedPropertyError WritePropertyBatch(uint64_t h,PropertyWrite_t* v,uint32_t n) override {
        for (uint32_t i=0;i<n;++i) {
            if (v[i].prop==Prop_ControllerRoleHint_Int32) {
                require(h==21 || h==22,"hand property owner");
                roles[h-21]=*static_cast<int32_t*>(v[i].pvBuffer)==
                    (h==21?TrackedControllerRole_LeftHand:TrackedControllerRole_RightHand);
            }
        }
        return Host::WritePropertyBatch(h,v,n);
    }
    EVRInputError CreateSkeletonComponent(uint64_t owner,const char* name,const char* path,const char* base,
            EVRSkeletalTrackingLevel level,const VRBoneTransform_t*,uint32_t,uint64_t* handle) override {
        const bool left=owner==21;
        require((left || owner==22) && !strcmp(name,left?"/input/skeleton/left":"/input/skeleton/right") &&
            !strcmp(path,left?"/skeleton/hand/left":"/skeleton/hand/right") && !strcmp(base,"/pose/raw") &&
            level==VRSkeletalTracking_Full,"hand component ABI");
        *handle=owner;
        return VRInputError_None;
    }
    EVRInputError UpdateSkeletonComponent(uint64_t handle,EVRSkeletalMotionRange range,
            const VRBoneTransform_t* b,uint32_t n) override {
        require((handle==21 || handle==22) && (range==VRSkeletalMotionRange_WithController ||
            range==VRSkeletalMotionRange_WithoutController) && n==31,"hand skeleton range");
        ++ranges[handle-21][range];
        const auto approx=[](float x,float y) { return std::abs(x-y)<1.e-5f; };
        // Test joints point along -Z. Index distal bone moves along local
        // +/-X, while the auxiliary bone remains relative to the palm.
        require(b[0].orientation.w==1 && b[0].position.v[3]==1 && approx(b[1].position.v[2],-.01f) &&
            approx(b[9].position.v[0],handle==21?.01f:-.01f) && approx(b[27].position.v[2],-.09f),
            "OpenXR to OpenVR hand basis");
        return VRInputError_None;
    }
    bool appButtons[8]{};
    EVRInputError CreateBooleanComponent(uint64_t owner,const char* name,uint64_t* handle) override {
        if (owner==20) return Host::CreateBooleanComponent(owner,name,handle);
        const char* app[]={"/input/psvrp_optical/click","/input/psvrp_held/click",
                           "/input/psvrp_index_pinch/click","/input/psvrp_middle_pinch/click"};
        for (unsigned i=0;i<4;++i) if (!strcmp(name,app[i]) && (owner==21 || owner==22)) {
            *handle=1010+4*(owner-21)+i;
            return VRInputError_None;
        }
        if (owner==21 && !strcmp(name,"/input/psvrp_claim/click")) { *handle=7; return VRInputError_None; }
        const char* paths[]={"/input/psvrp_a/click","/input/psvrp_claim/click",
                             "/input/psvrp_left/click","/input/psvrp_right/click",
                             "/input/psvrp_b/click","/input/psvrp_pad/touch"};
        const uint64_t devices[]={22,22,21,22,22,22};
        for (unsigned i=0;i<6;++i) if (!strcmp(name,paths[i]) && owner==devices[i]) {
            *handle=i+1;
            return VRInputError_None;
        }
        throw std::runtime_error("unexpected button");
    }
    EVRInputError UpdateBooleanComponent(uint64_t handle,bool state,double offsetSeconds) override {
        if (handle>=1010 && handle<1018) {
            appButtons[handle-1010]=state;
            return VRInputError_None;
        }
        if (handle==43 || handle>=1000) return Host::UpdateBooleanComponent(handle,state,offsetSeconds);
        require(handle>=1 && handle<=7,"unexpected button handle");
        buttons[handle-1]=state;
        return VRInputError_None;
    }
    EVRInputError CreateScalarComponent(uint64_t owner,const char* path,uint64_t* handle,EVRScalarType type,
                                       EVRScalarUnits units) override {
        if (owner==20) return Host::CreateScalarComponent(owner,path,handle,type,units);
        require(type==VRScalarType_Absolute && units==(owner==21 ? VRScalarUnits_NormalizedOneSided :
                VRScalarUnits_NormalizedTwoSided),"axis ABI");
        const char* paths[]={"/input/psvrp_pad/x","/input/psvrp_pad/y","/input/psvrp_t/value",
                             "/input/psvrp_stick/x","/input/psvrp_stick/y"};
        const uint64_t devices[]={22,22,21,22,22};
        for (unsigned i=0;i<5;++i) if (!strcmp(path,paths[i]) && owner==devices[i]) {
            *handle=61+i;
            return VRInputError_None;
        }
        throw std::runtime_error("unexpected axis path");
    }
    EVRInputError UpdateScalarComponent(uint64_t handle,float value,double) override {
        if (handle>=1000) return Host::UpdateScalarComponent(handle,value,0);
        require(handle>=61 && handle<=65 && std::abs(value)<=1.f,"axis handle or value");
        axes[handle-61]=value;
        return VRInputError_None;
    }
    EVRInputError CreatePoseComponent(uint64_t owner,const char* path,uint64_t* handle) override {
        if (owner==21 && !strcmp(path,"/pose/psvrp_gaze")) *handle=56;
        else if (owner==22 && !strcmp(path,"/pose/psvrp_gaze")) *handle=57;
        else if (owner>=20 && owner<=22 && !strcmp(path,"/pose/psvrp_target")) *handle=58+(owner-20);
        else throw std::runtime_error("unexpected pose path");
        return VRInputError_None;
    }
    EVRInputError UpdatePoseComponent(uint64_t handle,const HmdMatrix34_t* mat,double) override {
        if (handle==56) { leftLaser=*mat; return VRInputError_None; }
        require(handle>=57 && handle<=60,"pose owner");
        (handle==57 ? laser : offset[handle-58])=*mat;
        return VRInputError_None;
    }
};

template<class T>
struct InputMapping {
    std::wstring name;
    HANDLE handle{};
    T* data{};
    explicit InputMapping(std::wstring prefix) : name(prefix+std::to_wstring(GetCurrentProcessId())) {
        handle=CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,sizeof(T),name.c_str());
        require(handle && GetLastError()!=ERROR_ALREADY_EXISTS,"test input mapping");
        auto* p=MapViewOfFile(handle,FILE_MAP_WRITE,0,0,sizeof(T));
        require(p!=nullptr,"test input view");
        data=::new(p) T{};
        data->version=1;
        data->size=sizeof(T);
    }
    ~InputMapping() {
        UnmapViewOfFile(data);
        CloseHandle(handle);
    }
};

bool sameMatrix(const HmdMatrix34_t& actual,const HmdMatrix34_t& expected) {
    for (int i=0;i<3;++i) for (int j=0;j<4;++j)
        if (!(std::abs(actual.m[i][j]-expected.m[i][j])<1.e-5f)) return false;
    return true;
}

// Independently reconstruct the compositor's device * component transform.
// Check all columns, including roll, and the ray's origin in tracking space.
void checkLaser(const HandHost& host,const psvrp::hands::Snapshot& frame) {
    const auto& palm=host.palms[1];
    const auto& raw=frame.hands[1].joints[0];
    const auto [w,x,y,z]=palm.qRotation;
    require(palm.poseIsValid && palm.vecPosition[0]==raw.x && palm.vecPosition[1]==raw.y &&
            palm.vecPosition[2]==raw.z && std::abs(w-raw.qw)<1.e-5 && std::abs(x-raw.qx)<1.e-5 &&
            std::abs(y-raw.qy)<1.e-5 && std::abs(z-raw.qz)<1.e-5,"laser changed the raw palm");
    const double r[3][3]={{1-2*(y*y+z*z),2*(x*y-w*z),2*(x*z+w*y)},
                          {2*(x*y+w*z),1-2*(x*x+z*z),2*(y*z-w*x)},
                          {2*(x*z-w*y),2*(y*z+w*x),1-2*(x*x+y*y)}};
    HmdMatrix34_t world{};
    for (int i=0;i<3;++i) for (int j=0;j<4;++j) {
        double value=j==3 ? palm.vecPosition[i] : 0;
        for (int k=0;k<3;++k) value+=r[i][k]*host.laser.m[k][j];
        world.m[i][j]=float(value);
    }
    // Head at (1,2,3), +90 degrees around Y. Looking (.6,0,-.8) in head
    // coordinates must therefore yield (-.8,0,-.6) regardless of the palm.
    require(sameMatrix(world,{{{.6f,0,.8f,1},{0,1,0,2},{-.8f,0,.6f,3}}}),"right laser origin or direction");
}

void checkHands(bool missingProxy=false) {
    HandHost host;
    Mapping mapping({});
    auto& o=mapping.slot->request;
    o.eyes[0]={-1.2f,1,1.1f,-.9f,-.032f,0,0,0,0,0,1};
    o.eyes[1]={-1,1.2f,1.1f,-.9f,.032f,0,0,0,0,0,1};
    pvr1::Atomic(o.tag).store(pvr1::xrf1);
    namespace r=psvrp::routes;
    InputMapping<r::Snapshot> routes(L"Local\\PSVRP_Routes_Test_");
    InputMapping<psvrp::hands::Snapshot> hands(L"Local\\PSVRP_Hands_Test_");
    auto& sample=*routes.data;
    sample.signature=r::magic;
    constexpr uint32_t routeCount=10;
    sample.count=routeCount;
    sample.slots[0]={"psvrp_a",r::Right,r::Button,r::Index,1,{1}};
    sample.slots[1]={"psvrp_b",r::Right,r::Button,r::Lock,1,{0}};
    sample.slots[2]={"psvrp_left",r::Left,r::Button,0,1,{1}};
    sample.slots[3]={"psvrp_right",r::Right,r::Button,0,1,{0}};
    sample.slots[4]={"psvrp_t",r::Left,r::Trigger,0,1,{.7f}};
    sample.slots[5]={"psvrp_stick",r::Right,r::Joystick,0,1,{.1f,-.8f}};
    sample.slots[6]={"psvrp_pad",r::Right,r::Trackpad,0,1,{.2f,.5f,1}};
    sample.slots[7]={"psvrp_target",r::Right,r::Pose,0,1,{.1f,0,.2f,0,1,0,0}};
    sample.slots[8]={"psvrp_target",r::Left,r::Pose,0,1,{.1f,0,.2f,0,1,0,0}};
    sample.slots[9]={"psvrp_target",r::Hmd,r::Pose,0,1,{4,4,2,.5f,.5f,-.5f,.5f}};
    require(sample.validLayout() && sample.capture(r::Right)==r::Index && !sample.capture(r::Left),"valid PRT1 declarations");
    auto malformed=sample;
    malformed.slots[0].path[6]='/';
    require(!malformed.validLayout() && !malformed.matches(sample),"unsafe route name");
    malformed.slots[0]=sample.slots[1];
    require(!malformed.validLayout(),"duplicate route");
    malformed.slots[0]=sample.slots[0];
    malformed.slots[0].device=r::Left;
    require(malformed.validLayout() && malformed.capture(r::Left)==r::Index && !malformed.capture(r::Right),
            "independent hand capture");
    malformed.slots[0].device=r::Hmd;
    require(!malformed.validLayout(),"HMD capture");
    r::Reader reader;
    bool busy=false;
    require(reader.open(routes.name.c_str()),"PRT1 mapping");
    const auto layout=reader.poll(busy);
    require(layout && layout->matches(sample),"PRT1 declaration read");
    sample.sequence=1;
    require(!reader.poll(busy) && busy,"overlapping route update");
    sample.sequence=2;
    sample.count=r::capacity+1;
    require(!reader.poll(busy) && !busy,"route count");
    sample.count=routeCount;
    pvr::Provider provider(mapping.name.c_str(),hands.name.c_str(),routes.name.c_str());
    if (missingProxy) {
        SetEnvironmentVariableW(L"PSVRP_FUSION_LEFT",L"LHR-01234567");
        SetEnvironmentVariableW(L"PSVRP_FUSION_LEFT_PROFILE",L"index");
    }
    require(provider.Init(&host)==VRInitError_None,"hands init");
    pvr::HeadsetFixture::activateInputs(host.hmd);
    if (missingProxy) {
        require(!host.hands[0] && !host.hands[1],"racing fusion registration");
        provider.RunFrame();
        SetEnvironmentVariableW(L"PSVRP_FUSION_LEFT",nullptr);
        SetEnvironmentVariableW(L"PSVRP_FUSION_LEFT_PROFILE",nullptr);
        require(mapping.slot->fusion_sources==5,"missing proxy fallback not reported");
    }
    require(host.hands[0] && host.hands[1],"hand registration");
    mapping.pose(1,0);
    auto& frame=*hands.data;
    frame.signature=psvrp::hands::magic;
    frame.flags=psvrp::hands::head_valid|psvrp::hands::gaze_valid;
    frame.gaze_in_head[0]=.6f;
    frame.gaze_in_head[2]=-.8f;
    frame.gaze_ns=1;
    frame.pid=GetCurrentProcessId();
    frame.position[0]=1;
    frame.position[1]=2;
    frame.position[2]=3;
    constexpr float half=.70710678f;
    frame.rotation[1]=frame.rotation[3]=half;
    frame.sample_ns=1;
    frame.pose_id=sample.pose_id=1;
    sample.pinches[1]=r::Index;
    for (int i=0;i<2;++i) {
        auto& hand=frame.hands[i];
        hand.valid=0x03ffffff;
        // A quarter turn about Z leaves the mock finger chain along -Z.
        for (int j=0;j<26;++j) hand.joints[j]={i?.3f:-.3f,1.2f,-.01f*j,0,0,i?half:0.f,i?half:1.f};
        require(host.hands[i]->Activate(i+1)==VRInitError_None && host.roles[i],"hand role");
    }
    frame.tick_ms=GetTickCount64();
    provider.RunFrame();
    provider.RunFrame();
    for (int i=0;i<2;++i)
        require(host.palms[i].poseIsValid && host.hands[i]->GetPose().vecPosition[0]==frame.hands[i].joints[0].x &&
                host.ranges[i][0]==1 && host.ranges[i][1]==1,"palm and both skeletal ranges");
    require(host.buttons[2] && !host.buttons[3] && host.axes[2]==.7f && host.axes[3]==.1f && host.axes[4]==-.8f,
            "button, trigger and stick");
    constexpr HmdMatrix34_t identity={{{1,0,0,0},{0,1,0,0},{0,0,1,0}}};
    require(sameMatrix(host.offset[1],{{{-1,0,0,.4f},{0,1,0,-1.2f},{0,0,-1,.2f}}}) &&
            sameMatrix(host.offset[2],{{{0,1,0,-1.2f},{1,0,0,.2f},{0,0,-1,.2f}}}),
            "absolute target relative to each palm");
    sample.slots[7].active=0;
    provider.RunFrame();
    require(sameMatrix(host.offset[2],identity),"inactive pose on valid device");
    sample.slots[7].active=1;
    sample.slots[7].values[4]=0;
    provider.RunFrame();
    require(sameMatrix(host.offset[2],identity),"invalid absolute rotation");
    sample.slots[7].values[4]=1;

    // No HMD commands are needed for the right laser. A held request on the
    // very first sample must not click, even with a valid ray.
    checkLaser(host,frame);
    require(host.appButtons[0] && !host.appButtons[1] && host.appButtons[4] && !host.appButtons[5] &&
            host.appButtons[6] && !host.appButtons[7],"optical and application pinch independent of menu");
    require(!host.buttons[0] && host.buttons[1] && !host.buttons[4] && host.buttons[5] &&
            host.axes[0]==.2f && host.axes[1]==.5f,"initial laser ownership and pad");

    pvr::HeadsetRoutes headset;
    headset.configure(&*layout);
    headset.activate(20);
    headset.buttons(0x8105);
    require(host.headsetButtons[0] && !host.headsetButtons[1] && host.headsetButtons[2] &&
            !host.headsetButtons[3] && host.turn[0]==-1 && !host.turn[1],"HMD key order and negative turn");
    headset.buttons(0);
    require(!host.headsetButtons[0] && !host.headsetButtons[2] && !host.turn[0],"HMD release");
    headset.update(&frame,&sample);
    // Inverse(+90Y) * target leaves a +90X turn and a (1,2,3) offset.
    require(sameMatrix(host.offset[0],{{{1,0,0,1},{0,0,-1,2},{0,1,0,3}}}),"absolute target relative to HMD");
    ++sample.pose_id;
    headset.update(&frame,&sample);
    require(sameMatrix(host.offset[0],identity),"HMD origin from another sample");
    --sample.pose_id;
    frame.rotation[1]=frame.rotation[3]=0;
    headset.update(&frame,&sample);
    require(sameMatrix(host.offset[0],identity),"invalid HMD rotation");
    frame.rotation[1]=frame.rotation[3]=half;
    headset.update(&frame,&sample);
    headset.deactivate();
    require(sameMatrix(host.offset[0],identity) && host.buttons[1],"headset reset affected right laser");

    auto advance=[&] {
        sample.pose_id=++frame.pose_id;
        frame.gaze_ns=frame.sample_ns+=12'000'000;
        frame.tick_ms=GetTickCount64();
        provider.RunFrame();
    };
    auto& index=sample.slots[0].values[0];
    auto& middle=sample.slots[1].values[0];
    index=0;
    advance();
    index=1;
    advance();
    require(host.buttons[0] && !host.buttons[4],"right pinch did not click");
    middle=1;
    advance();
    require(host.buttons[0] && !host.buttons[4],"lock stole a click");
    // Losing gaze on the same hand sample releases the click. Neither
    // request can restart until an open hand is seen after recovery.
    frame.flags=psvrp::hands::head_valid;
    provider.RunFrame();
    require(!host.buttons[0] && !host.buttons[1] && !host.buttons[4] && sameMatrix(host.laser,identity),
            "gaze expiry left a captured laser");
    frame.flags|=psvrp::hands::gaze_valid;
    index=0;
    advance();
    require(!host.buttons[4],"lock started on gaze recovery");
    middle=0;
    advance();
    middle=1;
    advance();
    require(!host.buttons[0] && host.buttons[4],"lock did not start");
    // Rotate the whole right hand by +/-90 degrees around X and move it
    // across the room in successive samples. Move the eyes while locked.
    frame.gaze_in_head[0]=-.6f;
    for (int i=0;i<12;++i) {
        const float sign=(i&1) ? -1.f : 1.f;
        for (int j=0;j<26;++j)
            frame.hands[1].joints[j]={sign*.9f,.75f+sign*.01f*j,-.2f*i,sign*half,0,0,half};
        advance();
        checkLaser(host,frame);
        require(host.buttons[4] && !host.buttons[0],"moving palm lost the lock");
    }
    sample.slots[6].active=0;
    advance();
    require(!host.buttons[5] && host.axes[0]==0 && host.axes[1]==0,"inactive pad");
    const auto goodHand=frame.hands[1];
    frame.hands[1].valid=0;
    advance();
    require(!host.palms[1].poseIsValid && !host.buttons[1] && !host.buttons[4] &&
            sameMatrix(host.laser,identity),"tracking loss failed to release the right laser");
    frame.hands[1]=goodHand;
    frame.gaze_in_head[0]=.6f;
    advance();
    checkLaser(host,frame);
    require(!host.buttons[4],"held gesture recaptured after hand loss");
    middle=0;
    advance();
    index=1;
    advance();
    require(host.buttons[0],"pinch after hand recovery");

    auto lastAim=host.laser;
    frame.hands[1].valid=0;
    advance();
    require(!host.buttons[0] && sameMatrix(host.laser,lastAim) && host.palms[1].poseIsValid,
            "lost hand did not release click at its last aim");
    provider.RunFrame();
    require(!host.buttons[0] && !host.palms[1].poseIsValid && sameMatrix(host.laser,identity),
            "lost hand was not invalidated after release");
    frame.hands[1]=goodHand;
    advance();
    require(!host.buttons[0],"held index recaptured after hand loss");
    index=0;
    advance();
    index=1;
    advance();
    require(host.buttons[0],"new pinch after index release");

    // PHN1/PRT1 may still hold a pressed gesture when the host clears POS1.
    mapping.pose(0,0);
    provider.RunFrame();
    require(!host.buttons[0] && !host.buttons[2] && !host.axes[2] && !host.axes[3] && !host.axes[4] &&
            !host.palms[0].poseIsValid && !host.palms[1].poseIsValid && host.palms[1].deviceIsConnected &&
            sameMatrix(host.laser,identity) && sameMatrix(host.offset[0],identity),"active input during standby");
    mapping.pose(uint32_t(frame.pose_id+1),0);
    provider.RunFrame();
    require(!host.buttons[0] && !host.buttons[2] && !host.palms[1].poseIsValid,"old gestures on wake");
    advance();
    require(!host.buttons[0] && host.buttons[2] && host.palms[1].poseIsValid,"held pinch on wake");
    index=0;
    advance();
    index=1;
    advance();
    require(host.buttons[0],"pinch after wake");

    // A new route frame may lead PHN1 by one publication.
    frame.tick_ms=GetTickCount64();
    provider.RunFrame();
    ++sample.pose_id;
    sample.slots[2].values[0]=0;
    sample.slots[3].values[0]=1;
    provider.RunFrame();
    require(host.buttons[0] && host.buttons[2] && !host.buttons[3],"mismatched gesture or premature release");
    checkLaser(host,frame);
    ++frame.pose_id;
    frame.hands[0].valid&=~(1u<<17);
    frame.hands[1].joints[4]={};
    frame.tick_ms=GetTickCount64();
    provider.RunFrame();
    require(!host.palms[0].poseIsValid && !host.palms[1].poseIsValid && !host.buttons[2] && host.buttons[3],
            "invalid hand or quaternion reused a stale skeleton");
    require(!host.buttons[0] && sameMatrix(host.laser,identity) &&
            sameMatrix(host.offset[1],identity) && sameMatrix(host.offset[2],identity),
            "held offsets on untracked hands");
    sample.slots[4].values[0]=-1;
    sample.slots[5].values[0]=std::bit_cast<float>(0x7fc00000u);
    provider.RunFrame();
    require(!host.axes[2] && !host.axes[3] && !host.axes[4],"malformed axes");
    sample.slots[3].path[6]='x';
    provider.RunFrame();
    require(!host.buttons[3],"route layout changed under registered component");
    sample.slots[3].path[6]='r';
    frame.tick_ms=GetTickCount64()-30;
    provider.RunFrame();
    require(host.buttons[3],"active button");
    ++sample.pose_id;
    provider.RunFrame();
    require(!host.buttons[3],"held button after persistent mismatch");
    ++frame.pose_id;
    provider.RunFrame();
    require(host.buttons[3],"recovered input");
    frame.tick_ms=GetTickCount64()-160;
    provider.RunFrame();
    require(!host.buttons[3],"held button after tracking expiry");
    frame.tick_ms=GetTickCount64();
    provider.RunFrame();
    require(host.buttons[3],"button before deactivation");
    provider.Cleanup();
    require(!host.buttons[3],"button after deactivation");
    std::puts("PASS hand roles, skeletons, Dashboard laser, PRT1 components, synchronization and release");
}

void checkQuadPublication() {
    Mapping mapping({960,888,720,336,750,250,1,1});
    auto& slot=*mapping.slot;
    auto& h=slot.header;
    const pvr1::Pose pose{1,1,{0,0,0,0,0,0,1,.064f}};
    const uint8_t bytes[]{0,0,1,38,1};
    std::vector<uint8_t> plane(pvr1::aux_bytes);
    pvr1::Picture picture{pose,bytes,plane};
    picture.quad_mode=2;
    require(try_publish(slot,picture,1)==pvr1::Result::invalid,"tracked quad accepted without gaze");
    picture.focus_ns=100;
    require(try_publish(slot,picture,1)==pvr1::Result::published,"tracked quad publication");
    picture.quad_mode=0; // A foveated stereo image can also have a nonzero gaze timestamp.
    require(try_publish(slot,picture,2)==pvr1::Result::busy &&
            pvr1::Atomic(h.frame_seq).load()==2 && h.quad_mode==2,"busy changed published mode");
    pvr1::Atomic(h.ack).store(2);
    require(try_publish(slot,picture,2)==pvr1::Result::published &&
            pvr1::Atomic(h.frame_seq).load()==4 && !h.quad_mode,"stereo retained the previous mode");
}

void checkNarrowPublication() {
    Mapping mapping({7680,7104,4448,2056,1000,250,3,7});
    auto& slot=*mapping.slot;
    require(pvr1::configured(slot),"narrow profile rejected");
    slot.video.render_width=0;
    require(!pvr1::configured(slot),"malformed narrow profile treated as legacy");
    slot.video.render_width=7680;
    const pvr1::Pose pose{1,1,{0,0,0,0,0,0,1,.064f}};
    const uint8_t bytes[]{0,0,1,38,1};
    std::vector<uint8_t> plane(pvr1::aux_bytes);
    pvr1::Picture picture{pose,bytes,plane,{1584,1332},{1296,1332}};
    picture.quad_mode=1;
    require(try_publish(slot,picture,1)==pvr1::Result::invalid,"narrow quad accepted");
    picture.quad_mode=0;
    picture.focus_flags=1;
    require(try_publish(slot,picture,1)==pvr1::Result::invalid,"narrow uniform accepted");
    picture.focus_flags=0;
    require(try_publish(slot,picture,1)==pvr1::Result::published,"narrow fallback publication");
    auto& h=slot.header;
    require(h.width==4448 && h.height==2056 && h.left.x==1584 && slot.right.x==1296
            && !h.focus_ns && !h.quad_mode && !slot.focus_flags,"narrow fallback metadata");
}

constexpr pvr1::VideoConfig aadtProfile{5184,5184,2176,3136,1000,400,1,11};

void checkProjectionSwitch() {
    struct ProjectionHost final : Host {
        HmdRect2_t frustum[2]{};
        HmdMatrix34_t eye[2]{};
        unsigned updates{},rects{},refreshes{};
        float ipd{};
        void SetDisplayEyeToHead(uint32_t id,const HmdMatrix34_t& l,const HmdMatrix34_t& r) override {
            require(id==0,"projection device");
            eye[0]=l;
            eye[1]=r;
            ++updates;
        }
        void SetDisplayProjectionRaw(uint32_t id,const HmdRect2_t& l,const HmdRect2_t& r) override {
            require(id==0,"frustum device");
            frustum[0]=l;
            frustum[1]=r;
            ++rects;
        }
        void VendorSpecificEvent(uint32_t id,EVREventType type,const VREvent_Data_t&,double) override {
            require(id==0 && type==VREvent_LensDistortionChanged &&
                    updates==refreshes+1 && rects==updates,"refresh before both render cameras are ready");
            ++refreshes;
        }
        ETrackedPropertyError WritePropertyBatch(PropertyContainerHandle_t h,PropertyWrite_t* v,uint32_t n) override {
            for (uint32_t i=0;i<n;++i) if (v[i].prop==Prop_UserIpdMeters_Float)
                ipd=*static_cast<float*>(v[i].pvBuffer);
            return Host::WritePropertyBatch(h,v,n);
        }
    } host;
    Mapping mapping(aadtProfile);
    auto& slot=*mapping.slot;
    constexpr float x=1.09125505f,y=.932472875f,s=.043619387f,w=.99904822f;
    slot.request.eyes[0]={-x,x,y,-y,-.035345f,0,0,0,s,0,w};
    slot.request.eyes[1]={-x,x,y,-y, .035345f,0,0,0,-s,0,w};
    const auto original=slot.request.eyes;
    pvr1::Atomic(slot.request.tag).store(pvr1::xrf1);
    pvr1::Atomic(slot.projection_request).store(1);
    pvr::Provider provider(mapping.name.c_str());
    require(provider.Init(&host)==VRInitError_None && host.hmd,"projection registration");
    auto& device=pvr::HeadsetFixture::activateInputs(host.hmd);
    const auto read=[&](int side) {
        std::array<float,4> raw{};
        device.GetProjectionRaw(side ? Eye_Right : Eye_Left,&raw[0],&raw[1],&raw[2],&raw[3]);
        return raw;
    };
    // Fixed Lab renderEye results for 95 x 86 degrees and opposite 5-degree
    // cant. Swapping signs or applying the fitted offset in head space fails.
    constexpr float reference[2][7]{
        {-1.14229531f,1.12481057f,-.96761163f,.96858517f,-.03138583f,-.00127652f,-.05266266f},
        {-1.12881297f,1.13720427f,-.96600366f,.96861314f, .03040916f,-.00172762f,-.05135809f},
    };
    auto check=[&](bool corrected,bool notify) {
        for (int i=0;i<2;++i) {
            const auto f=read(i);
            const std::array<float,4> native{-x,x,-y,y};
            for (int j=0;j<4;++j)
                require(corrected ? std::abs(f[j]-reference[i][j])<1e-6f : f[j]==native[j],"render frustum");
            if (!notify) continue;
            const auto& rect=host.frustum[i];
            require(rect.vTopLeft.v[0]==f[0] && rect.vTopLeft.v[1]==f[2] &&
                    rect.vBottomRight.v[0]==f[1] && rect.vBottomRight.v[1]==f[3],"frustum notification");
            for (int j=0;j<3;++j)
                require(std::abs(host.eye[i].m[j][3]-(corrected ? reference[i][4+j] : original[i][4+j]))<1e-6f,
                        "calibrated centre");
            require(std::abs(host.eye[i].m[0][2]-(i ? -1.f : 1.f)*2*s*w)<1e-6f,"eye cant preserved");
        }
        require(slot.request.eyes==original,"mutated native optics");
    };
    check(true,false); // Saved preference before the first GetProjectionRaw.
    unsigned reports=0;
    for (const uint32_t request:{0u,1u,0u,1u,7u,0u}) {
        pvr1::Atomic(slot.projection_request).store(request);
        device.update(100); // PostPresent must not send SteamVR notifications.
        require(host.updates==reports && host.rects==reports,"projection update outside RunFrame");
        provider.RunFrame();
        provider.RunFrame();
        ++reports;
        require(host.updates==reports && host.rects==reports && host.refreshes==reports,
                "duplicate or missing projection update");
        require(pvr1::Atomic(slot.projection_mode).load()==(request>1 ? 3 : request+1),"projection receipt");
        check(request==1,true);
        require(std::abs(host.ipd-(request==1 ? .06181f : .07069f))<.00001f,"effective separation");
    }
    provider.Cleanup();
    require(!pvr1::Atomic(slot.projection_mode).load(),"stale projection after cleanup");
    std::puts("PASS B3110 direct projection, canted eyes, cold selection, live changes and native restore");
}

void checkStandby(pvr1::VideoConfig profile) {
    struct SceneHost final : Host {
        VREvent_t pending{};
        bool PollNextEvent(VREvent_t* event,uint32_t bytes) override {
            if (!pending.eventType) return false;
            require(bytes==sizeof(*event),"event size");
            *event=pending;
            pending={};
            return true;
        }
    } host;
    Mapping mapping(profile);
    auto& o=mapping.slot->request;
    o.eyes[0]={-1.2f,1,1.1f,-.9f,-.032f,0,0,0,0,0,1};
    o.eyes[1]={-1,1.2f,1.1f,-.9f,.032f,0,0,0,0,0,1};
    pvr1::Atomic(o.tag).store(pvr1::xrf1);
    auto& h=mapping.slot->header;
    pvr::Provider provider(mapping.name.c_str());
    require(provider.Init(&host)==VRInitError_None && host.hmd,"standby registration");
    auto& device=pvr::HeadsetFixture::activateInputs(host.hmd);
    provider.RunFrame();
    require(!provider.ShouldBlockStandbyMode() && host.pose.deviceIsConnected && !host.pose.poseIsValid &&
            host.proximityAdvertised && host.proximityReports==1 && !host.present,"initial idle HMD");
    // This host has no hand reader. Dashboard and scene events must still
    // reach Direct Mode, including after returning to an empty space.
    const auto system=[&](bool owned){return pvr::HeadsetFixture::systemLayer(device,owned);};
    require(system(true) && !system(false),"idle system layer");
    host.pending.eventType=VREvent_SceneApplicationChanged;
    host.pending.data.process.pid=GetCurrentProcessId();
    provider.RunFrame();
    require(!system(true) && !system(false),"game alpha is not UI");
    host.pending.eventType=VREvent_DashboardActivated;
    provider.RunFrame();
    require(system(true) && !system(false),"dashboard ownership");
    host.pending.eventType=VREvent_DashboardDeactivated;
    provider.RunFrame();
    require(!system(true),"dashboard closed in game");
    host.pending.eventType=VREvent_SceneApplicationChanged;
    provider.RunFrame();
    require(system(true) && !system(false),"game exited");
    mapping.pose(7,.25f);
    mapping.gaze(1,0);
    if (profile.aadt()) device.update(100); // Simulate the last PostPresent before SteamVR pauses.
    else provider.RunFrame();
    const auto before=pvr::HeadsetFixture::current(device);
    require(host.pose.poseIsValid && host.present && host.gaze.bTracked && before.id==7 &&
            pvr::currentSource(h,before,before,GetTickCount64()),"valid input before standby");
    pvr1::Atomic(h.pose_seq).fetch_add(1);
    pvr1::Atomic(h.pose_words[0]).store(0);
    pvr1::Atomic(h.pose_words[1]).store(0);
    provider.RunFrame();
    require(!pvr::poseCleared(h) && host.pose.poseIsValid && host.present,"torn read caused standby");
    mapping.pose(0,0);
    require(!pvr::currentSource(h,before,before,GetTickCount64()),"encoded frame crossed host reset");
    provider.RunFrame();
    const auto asleep=device.GetPose();
    require(host.proximityReports==3 && !host.present && !host.pose.poseIsValid && host.pose.deviceIsConnected &&
            asleep.deviceIsConnected && !asleep.poseIsValid && asleep.result==TrackingResult_Running_OutOfRange &&
            !host.gaze.bActive && !host.gaze.bValid && !host.gaze.bTracked,"reset retained active HMD input");
    provider.EnterStandby();
    provider.RunFrame();
    mapping.gaze(0,0);
    mapping.pose(8,.5f);
    provider.RunFrame(); // No Present or LeaveStandby required to wake.
    const auto after=pvr::HeadsetFixture::current(device);
    require(host.hmd==&device && !host.quitRequests && host.proximityReports==4 && host.present &&
            host.pose.poseIsValid && host.pose.vecPosition[0]==.5 && after.id==8 && !host.gaze.bTracked &&
            !pvr::currentSource(h,before,after,GetTickCount64()) && pvr::currentSource(h,after,after,GetTickCount64()),
            "resume required compositor or reused previous image");
    provider.LeaveStandby();
    // A silent client can stop supplying poses before the host sees EOF.
    waitUntil([&] {
        provider.RunFrame();
        return !host.present;
    },"missing tracking timeout");
    require(GetTickCount64()-after.tick>250 && host.pose.deviceIsConnected &&
            !host.pose.poseIsValid && host.proximityReports==5,"silent client did not enter standby");
    mapping.pose(9,.75f);
    provider.RunFrame();
    require(host.present && host.pose.vecPosition[0]==.75 && !host.quitRequests,"resume after pose timeout");
    provider.Cleanup();
    std::puts("PASS registered HMD standby, seqlock, cleared gaze, dropped old frames and RunFrame wake");
}

void checkAadtPublication() {
    Mapping mapping(aadtProfile);
    auto& slot=*mapping.slot;
    auto& h=slot.header;
    for (unsigned rate:{19u,20u,600u,1000u,1001u}) {
        h.mbps=rate;
        require(pvr1::configured(slot)==(rate>=20 && rate<=1000),"AADT bitrate");
    }
    h.mbps=600;
    h.fps=45;
    require(!pvr1::configured(slot),"AADT fps");
    h.fps=90;
    slot.video.render_width=0;
    require(!pvr1::configured(slot),"AADT treated as legacy");
    slot.video=aadtProfile;
    const pvr1::Pose pose{1,1,{0,0,0,0,0,0,1,.064f}};
    uint8_t bytes[]{0,0,0,1,0x65,0,0,1,0x65,0x80,5,0,0,0};
    std::vector<uint8_t> plane(pvr1::aux_bytes);
    pvr1::Picture picture{pose,bytes,plane,{1527,3652},{2602,2602}};
    auto reject=[&](const char* why) { require(try_publish(slot,picture,1)==pvr1::Result::invalid,why); };
    bytes[10]=6; reject("truncated right eye"); bytes[10]=5;
    bytes[5]=1; reject("missing right Annex B"); bytes[5]=0;
    picture.right.x=2600; reject("unsnapped right centre"); picture.right.x=2602;
    picture.live_depth=true; reject("AADT depth"); picture.live_depth=false;
    picture.quad_mode=3; reject("AADT invalid mode");
    picture.quad_mode=2; reject("AADT tracked quad without gaze");
    picture.quad_mode=1; picture.focus_ns=7; reject("AADT fixed quad with gaze");
    picture.quad_mode=2;
    picture.focus_flags=1; reject("AADT uniform"); picture.focus_flags=0;
    picture.left.y=3653; reject("AADT quad unsnapped centre"); picture.left.y=3652;
    picture.live_depth=true; reject("AADT quad depth"); picture.live_depth=false;
    for (const auto mode:{2u,1u,0u}) {
        picture.quad_mode=mode;
        picture.focus_ns=mode==1 ? 0 : 7;
        require(try_publish(slot,picture,3-mode)==pvr1::Result::published,"AADT publication");
        require(h.quad_mode==mode && h.focus_ns==picture.focus_ns,"AADT quad transition");
        pvr1::Atomic(h.ack).store(pvr1::Atomic(h.frame_seq).load());
    }
    require(h.width==2176 && h.height==3136 && h.left.x==1527 && slot.right.x==2602 &&
            h.length==sizeof(bytes) && !std::memcmp(slot.hevc,bytes,sizeof(bytes)),"AADT pair metadata");
}

void checkFactory(const wchar_t* path) {
    auto dll=LoadLibraryExW(path,nullptr,LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
    require(dll!=nullptr,"load driver DLL");
    using Factory=void*(*)(const char*,int*);
    const auto factory=std::bit_cast<Factory>(GetProcAddress(dll,"HmdDriverFactory"));
    require(factory!=nullptr,"factory export");
    int error=-1;
    require(!factory("invalid",&error) && error==VRInitError_Init_InterfaceNotFound,"unknown interface");
    auto provider=static_cast<IServerTrackedDeviceProvider*>(factory(IServerTrackedDeviceProvider_Version,&error));
    require(provider && !error && provider->GetInterfaceVersions(),"server provider export");
    FreeLibrary(dll);
}

using Direct=IVRDriverDirectModeComponent;

// The image has red/blue on the left and green/yellow on the right, top to bottom.
struct Compositor {
    ComPtr<ID3D11Device> dev;
    ComPtr<ID3D11DeviceContext> context;
    ComPtr<ID3D11Texture2D> sync;
    ComPtr<IDXGIKeyedMutex> key;
    HANDLE syncHandle{};
    Direct::SubmitLayerPerEye_t layer[2]{};

    Compositor(Direct& direct,uint64_t luid, const pvr1::VideoConfig& video) {
        ComPtr<IDXGIFactory1> factory;
        require(SUCCEEDED(CreateDXGIFactory1(IID_PPV_ARGS(&factory))),"DXGI factory");
        for (unsigned i=0; !dev; ++i) {
            ComPtr<IDXGIAdapter1> adapter;
            require(SUCCEEDED(factory->EnumAdapters1(i,&adapter)),"advertised adapter missing");
            DXGI_ADAPTER_DESC1 desc{};
            require(SUCCEEDED(adapter->GetDesc1(&desc)),"adapter description");
            if (std::bit_cast<uint64_t>(desc.AdapterLuid)!=luid) continue;
            require(pvr::hardwareBackend(desc.VendorId)==(testAmf?pvr::Backend::Amf:pvr::Backend::Nvenc),
                    "compositor on the wrong vendor");
            std::printf("Test adapter: %ls\n",desc.Description);
            require(SUCCEEDED(D3D11CreateDevice(adapter.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,0,nullptr,0,
                D3D11_SDK_VERSION,&dev,nullptr,&context)),"compositor D3D11 device");
        }
        D3D11_TEXTURE2D_DESC d{};
        d.Width=d.Height=4;
        d.MipLevels=d.ArraySize=d.SampleDesc.Count=1;
        d.Format=DXGI_FORMAT_R8G8B8A8_UNORM;
        d.BindFlags=D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
        d.MiscFlags=D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX;
        require(SUCCEEDED(dev->CreateTexture2D(&d,nullptr,&sync)),"sync texture");
        ComPtr<IDXGIResource> resource;
        require(SUCCEEDED(sync.As(&key)) && SUCCEEDED(sync.As(&resource)) &&
                SUCCEEDED(resource->GetSharedHandle(&syncHandle)),"sync handle");
        require(key->AcquireSync(0,1000)==S_OK,"acquire sync");

        for (int i=0;i<2;++i) {
            const uint32_t w=video.dynamic()?video.render_width:64;
            const uint32_t h=video.dynamic()?video.render_height:64;
            Direct::SwapTextureSetDesc_t spec{w,h,DXGI_FORMAT_R8G8B8A8_UNORM,1};
            Direct::SwapTextureSet_t set{};
            direct.CreateSwapTextureSet(GetCurrentProcessId(),&spec,&set);
            auto &eye=layer[i];
            eye.hTexture=set.rSharedTextureHandles[0];
            eye.bounds={0,0,1,1};
            eye.mHmdPose={{{1,0,0,0},{0,1,0,1.5f},{0,0,1,-.125f}}};
            ComPtr<ID3D11Texture2D> texture;
            require(eye.hTexture && SUCCEEDED(dev->OpenSharedResource(
                reinterpret_cast<HANDLE>(eye.hTexture),IID_PPV_ARGS(&texture))),"open swap texture");
            std::vector<uint32_t> rgb(w*h,i ? 0xff00ff00u : 0xff0000ffu);
            std::fill(rgb.begin()+w*(h/2),rgb.end(),i ? 0xff00ffffu : 0xffff0000u);
            context->UpdateSubresource(texture.Get(),0,nullptr,rgb.data(),w*4,0);
        }
        context->Flush();
        require(SUCCEEDED(key->ReleaseSync(0)),"release sync");
    }
};

// SteamVR delegates every XR swapchain after the driver enables texture
// sets. Test real shared handles at dimensions unrelated to any four-view grid.
void checkStereoTextures(Direct& direct, ID3D11Device* device) {
    struct Format { DXGI_FORMAT resource,view; bool depth; };
    const Format cases[]={
        {DXGI_FORMAT_R8G8B8A8_TYPELESS,DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,false},
        {DXGI_FORMAT_B8G8R8A8_TYPELESS,DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,false},
        {DXGI_FORMAT_B8G8R8X8_TYPELESS,DXGI_FORMAT_B8G8R8X8_UNORM_SRGB,false},
        {DXGI_FORMAT_R10G10B10A2_TYPELESS,DXGI_FORMAT_R10G10B10A2_UNORM,false},
        {DXGI_FORMAT_R16G16B16A16_TYPELESS,DXGI_FORMAT_R16G16B16A16_FLOAT,false},
        {DXGI_FORMAT_R32G32B32A32_TYPELESS,DXGI_FORMAT_R32G32B32A32_FLOAT,false},
        {DXGI_FORMAT_R16_TYPELESS,DXGI_FORMAT_D16_UNORM,true},
        {DXGI_FORMAT_R24G8_TYPELESS,DXGI_FORMAT_D24_UNORM_S8_UINT,true},
        {DXGI_FORMAT_R32_TYPELESS,DXGI_FORMAT_D32_FLOAT,true},
        {DXGI_FORMAT_R32G8X24_TYPELESS,DXGI_FORMAT_D32_FLOAT_S8X24_UINT,true}
    };
    for (auto [format,view,depth]:cases) for (unsigned count:{1u,9u}) {
        Direct::SwapTextureSetDesc_t spec{depth?319u:173u,depth?181u:137u,uint32_t(format),count};
        Direct::SwapTextureSet_t set{};
        direct.CreateSwapTextureSet(GetCurrentProcessId(),&spec,&set);
        for (const auto handle:set.rSharedTextureHandles) {
            ComPtr<ID3D11Texture2D> image;
            require(handle && SUCCEEDED(device->OpenSharedResource(
                reinterpret_cast<HANDLE>(handle),IID_PPV_ARGS(&image))),"open ordinary XR texture");
            D3D11_TEXTURE2D_DESC d{};
            image->GetDesc(&d);
            require(d.Width==spec.nWidth && d.Height==spec.nHeight && d.Format==format &&
                    d.SampleDesc.Count==1 && (d.BindFlags&D3D11_BIND_SHADER_RESOURCE),"XR dimensions / format");
            if (depth) {
                ComPtr<ID3D11DepthStencilView> depthView;
                D3D11_DEPTH_STENCIL_VIEW_DESC dv{};
                dv.Format=view; dv.ViewDimension=D3D11_DSV_DIMENSION_TEXTURE2D;
                require(SUCCEEDED(device->CreateDepthStencilView(image.Get(),&dv,&depthView)),"XR depth view");
            } else {
                ComPtr<ID3D11RenderTargetView> colorView;
                D3D11_RENDER_TARGET_VIEW_DESC cv{};
                cv.Format=view; cv.ViewDimension=D3D11_RTV_DIMENSION_TEXTURE2D;
                require(SUCCEEDED(device->CreateRenderTargetView(image.Get(),&cv,&colorView)),"XR color view");
            }
        }
        direct.DestroySwapTextureSet(set.rSharedTextureHandles[0]);
    }
    std::puts("PASS ordinary XR texture sets (10 typeless formats, 1/9, two D3D11 devices)");
}

// The first frame uses a single horizontal swapchain, then four distinct
// swapchains. Re-submit that second set unchanged across live VID4 switches.
void submitQuad(Direct& direct,Compositor& scene,psvrp_quad::Queue& queue,unsigned serial,
                psvrp_quad::Frame& frame,bool reopen=false) {
    if (serial<=2 || reopen) frame.render=pvr1::Atomic(queue.activeRender).load();
    const auto g=psvrp_quad::applicationGeometry(psvrp_quad::geometry(queue.video),frame.render);
    const bool fixed=serial==1;
    const bool strip=fixed || reopen;
    // UE's 5184 profile uses a 7600x2072 BGRA strip. Keep the same logical
    // red/green wide views and blue/white insets for either memory layout.
    const bool bgra=frame.render==5184;
    const uint32_t format=bgra?DXGI_FORMAT_B8G8R8A8_TYPELESS:DXGI_FORMAT_R8G8B8A8_TYPELESS;
    const uint32_t colors[]={bgra?0xffff0000u:0xff0000ffu,0xff00ff00u,
                             bgra?0xff0000ffu:0xffff0000u,0xffffffffu};
    frame.pid=GetCurrentProcessId();
    frame.serial=serial;
    if (queue.video.aadt()) {
        frame.region[0]=psvrp_quad::regionAt(fixed ? 1.2f/2.2f : .82f,.55f,g.render);
        frame.region[1]=psvrp_quad::regionAt(fixed ? 1.f/2.2f : .18f,.55f,g.render);
        frame.fence=queue.fence;
        // An invalid rectangle on the newer submission must not resurrect
        // the previous inset even though the wide handles are unchanged.
        if (serial==3) frame.region[0].width=0;
    } else {
        frame.crop[0]={1440,1332};
        frame.crop[1]={strip?1440u:1368u,1332};
    }
    frame.gazeNs=fixed?0:1234567+serial;
    const unsigned allocate=strip?1u:serial==2?4u:0u;
    if (allocate) require(scene.key->AcquireSync(0,1000)==S_OK,"quad write sync");
    for (unsigned i=0;i<allocate;++i) {
        const auto [w,h]=strip?g.strip():(i<2?g.wide:g.detail);
        Direct::SwapTextureSetDesc_t spec{w,h,format,9};
        Direct::SwapTextureSet_t set{};
        direct.CreateSwapTextureSet(frame.pid,&spec,&set);
        const auto handle=set.rSharedTextureHandles[0];
        ComPtr<ID3D11Texture2D> image;
        require(handle && SUCCEEDED(scene.dev->OpenSharedResource(
            reinterpret_cast<HANDLE>(handle),IID_PPV_ARGS(&image))),"open quad image");
        std::vector<uint32_t> pixels(w*h,colors[i]);
        if (strip) {
            for(unsigned j=0;j<4;j++) for(unsigned y=0;y<h;y++)
                std::fill_n(pixels.begin()+w*y+g.left(j),j<2?g.wide.width:g.detail.width,colors[j]);
            for(auto& id:frame.handle) id=handle;
        } else frame.handle[i]=handle;
        scene.context->UpdateSubresource(image.Get(),0,nullptr,pixels.data(),w*4,0);
    }
    if (allocate) {
        scene.context->Flush();
        require(SUCCEEDED(scene.key->ReleaseSync(0)),"quad write release");
    }
    Direct::SubmitLayerPerEye_t views[2]{scene.layer[0],scene.layer[1]};
    for(unsigned i=0;i<2;i++) {
        views[i].hTexture=frame.handle[i];
        if(strip) views[i].bounds={float(g.left(i))/g.strip().width,0,
                                  float(g.left(i+1))/g.strip().width,float(g.wide.height)/g.strip().height};
    }
    {
        psvrp_quad::Access access(&queue);
        require(bool(access),"quad metadata access");
        frame.tick=GetTickCount64();
        queue.frames[serial%8]=frame;
    }
    direct.SubmitLayer(views);
}

void checkQuadFocus(const pvr1::Layout& slot,const aadt_profile::Profile& tier,unsigned id) {
    const auto& h=slot.header;
    const bool fixed=id==1;
    require(h.quad_mode==(fixed?1u:2u) && h.focus_ns==(fixed?0:1234567+id) &&
            h.left.x==(fixed?tier.snap(1.2f/2.2f):tier.last) &&
            slot.right.x==(fixed?tier.snap(1.f/2.2f):tier.first) &&
            h.left.y==tier.snap(.55f) && slot.right.y==h.left.y,
            "quad gaze not quantized for the active VID4 profile");
}

bool gpuAv1=false,hevc10=false,av110=false;
void checkKey(std::span<const uint8_t> b,bool avc,bool av1=false) {
    if (av1) {
        bool sequence=false;
        while (!b.empty()) {
            const auto type=(b[0]>>3)&15;
            require((b[0]&0x87)==2,"unexpected AV1 header");
            b=b.subspan(1);
            uint64_t size=0;
            for (unsigned shift=0;;shift+=7) {
                require(!b.empty() && shift<56,"invalid OBU size");
                const auto v=b.front();
                b=b.subspan(1);
                size|=uint64_t(v&127)<<shift;
                if (!(v&128)) break;
            }
            require(size<=b.size(),"truncated OBU");
            if (type==1 && size) sequence=true;
            if (type==6 || type==3) {
                require(sequence && size && (b[0]&0xf0)==0x10,"expected AV1 sequence and visible key");
                return;
            }
            b=b.subspan(size);
        }
        throw std::runtime_error("missing AV1 key");
    }
    unsigned sets=0;
    bool idr=false;
    for (size_t i=0;i+4<b.size();++i) {
        if (b[i] || b[i+1] || b[i+2]!=1) continue;
        if (avc) {
            const auto type=b[i+3]&31;
            if (type==7 || type==8) sets|=1u<<(type-7);
            // NVENC emits PPS and SPS IDs of zero (one '1' bit each).
            // The following bit is entropy_coding_mode_flag, 0 for CAVLC.
            if (type==8) require((b[i+4]&0xe0)==0xc0,"expected AVC PPS 0, SPS 0 and CAVLC");
            if (type==5) idr=true;
            continue;
        }
        const auto type=(b[i+3]>>1)&63;
        if (type>=32 && type<=34) sets|=1u<<(type-32);
        if (type==19 || type==20) idr=true;
    }
    require(sets==(avc?3u:7u) && idr,"missing parameter set or IDR");
}

// Start at 1728. Keep the same game's swap sets, pose sequence, OpenVR
// activation and shared mapping through every switch, including failures.
void testVideoChanges(pvr::Provider& provider,Host& host,Mapping& mapping,IVRDisplayComponent& display,
                      Direct& direct,Compositor& scene,unsigned& frames,
                      psvrp_quad::Queue* queue,psvrp_quad::Frame& quadFrame) {
    auto& slot=*mapping.slot;
    auto& h=slot.header;
    auto& control=slot.video_control;
    const bool square=slot.video.video_width==slot.video.video_height;
    uint32_t request=0,accepted=0,render=slot.video.render_width;
    uint32_t preset=slot.video.preset,codec=slot.video.avc()?0:1;
    const auto sync=reinterpret_cast<SharedTextureHandle_t>(scene.syncHandle);
    auto change=[&](uint32_t next,uint32_t rate,uint32_t quality=0,uint32_t format=0,bool valid=true,
                    bool reopen=false) {
        const auto reports=host.renderReports;
        const bool resize=valid && render!=next;
        const bool restart=resize || (valid && quality && (quality!=preset || format!=codec));
        control.render_size=next;
        control.mbps=rate;
        control.preset=quality;
        control.codec=format;
        pvr1::Atomic(control.request_id).store(++request,std::memory_order_release);
        if (request==1) {
            // The host still owns frame 10. Queue one stale draw as well.
            direct.SubmitLayer(scene.layer);
            direct.Present(sync);
            Sleep(25);
            require(!pvr1::Atomic(control.reply_id).load() && !control.frame_config_id &&
                    pvr1::Atomic(h.frame_seq).load()==2*frames,"changed before ACK");
            if (queue) require(pvr1::Atomic(queue->activeRender).load()==render,"premature quad resize");
            pvr1::Atomic(h.ack).store(2*frames);
        }
        const auto id=++frames;
        auto draw=[&] {
            const float x=float(id)/1024;
            mapping.pose(id,x);
            waitUntil([&] {
                provider.RunFrame();
                return host.pose.poseIsValid && host.pose.vecPosition[0]==x;
            },"lost tracking during live switch");
            for (auto& eye:scene.layer) eye.mHmdPose.m[0][3]=x;
            if (queue && reopen) {
                psvrp_quad::Frame fresh{};
                submitQuad(direct,scene,*queue,id,fresh,true);
                require(fresh.render==render,"reopened game received stale quad dimensions");
            } else if (queue) submitQuad(direct,scene,*queue,id,quadFrame);
            else direct.SubmitLayer(scene.layer);
            mapping.gaze(id,0);
            direct.Present(sync);
        };
        // The second switch changes only the encoder. A draw waiting on
        // the previous ACK must be carried across, without another Present.
        if (request==2) {
            draw();
            require(pvr1::Atomic(control.reply_id).load()==accepted,"codec changed before ACK");
            pvr1::Atomic(h.ack).store(2*(id-1));
        }
        waitUntil([&]{return pvr1::Atomic(control.reply_id).load(std::memory_order_acquire)==request;},
                  "no live video reply");
        if (valid && control.error) std::fprintf(stderr,"live %u @ %u P%u codec=%u failed %08x\n",
                                               next,rate,quality,format,control.error);
        require((control.error==0)==valid,"unexpected live video result");
        if (valid) {
            accepted=request; render=next;
            if (quality) { preset=quality; codec=format; }
        } else {
            require(control.error==uint32_t(E_INVALIDARG),"expected invalid argument");
            pvr1::Atomic(slot.request_idr).store(1);
        }
        require(slot.video.render_width==1728 && h.mbps==600 && slot.video.preset==1 &&
                slot.video.input_flags==11,"startup config mutated");
        if (queue) require(pvr1::Atomic(queue->activeRender).load()==render &&
                           queue->video.render_width==1728 && quadFrame.render==1728,
                           "quad recommendation mismatch or running game resized");
        const auto tier=aadt_profile::profile(render);
        uint32_t w=0,y=0,x0=0,y0=0;
        display.GetRecommendedRenderTargetSize(&w,&y);
        require(w==render && y==render,"live recommended size");
        display.GetEyeOutputViewport(Eye_Right,&x0,&y0,&w,&y);
        require(x0==render && !y0 && w==render && y==render,"live eye viewport");
        int left=0,top=0;
        display.GetWindowBounds(&left,&top,&w,&y);
        require(w==2*render && y==render,"live display bounds");
        if (request!=2) draw();
        require(host.renderReports==reports+unsigned(resize) && host.lastRender==render,
                "missing or duplicate recommendation");
        require(host.resolutionRefreshes==host.renderReports && host.displayHz==float(pvr::refresh),
                "settings refresh must match accepted resizes and preserve display frequency");
        direct.PostPresent(nullptr);
        waitUntil([&]{return pvr1::Atomic(h.frame_seq).load()==2*id;},"no live frame");
        require(h.pose_id==id && control.frame_config_id==accepted && h.width==(codec>=5?3*tier.width:tier.width) &&
                h.height==(square?tier.width:tier.height),"stale live frame metadata");
        if (queue) checkQuadFocus(slot,tier,id);
        else require(h.left.validAadt(tier) && slot.right.validAadt(tier) && h.focus_ns==0x1200000000ULL+id,
                     "live focus mismatch");
        const std::span<const uint8_t> data(slot.hevc,h.length);
        require(pvr1::video_pair(data,codec==2 || codec==4 || codec==7 || codec==8),"broken live pair");
        if (restart || !valid) {
            uint32_t size;
            std::memcpy(&size,data.data()+data.size()-4,4);
            checkKey(data.first(size),!codec,codec==2 || codec==4 || codec==7 || codec==8);
            checkKey(data.subspan(size,data.size()-4-size),!codec,codec==2 || codec==4 || codec==7 || codec==8);
        }
        if (request!=1) pvr1::Atomic(h.ack).store(2*id);
    };
    change(1920,227);
    change(1920,227,1,1); // same size and rate, AVC -> HEVC
    change(1920,227,3,1);
    change(1920,227,5,1);
    change(1920,20,5,1);
    change(1920,1000);    // older host, preserve HEVC P5
    change(1920,300,0,1,false);
    change(1920,300,3,9,false);
    if (!square) {
        change(1920,300,1,6);
        if (gpuAv1) change(1920,300,1,7);
        if (av110) change(1920,300,1,8);
        change(1920,300,1,1);
    }
    if (hevc10) {
        change(1920,300,3,3);
        change(1920,160,3,3);
        if (!square) {
            change(1920,160,3,5);
            change(3480,160,3,5,false);
            change(1920,160,3,3);
        }
        if (av110) change(1920,300,3,4);
        change(1920,300,5,1);
    }
    if (gpuAv1) {
        change(1920,300,5,2);
        change(1920,512,5,2);
        change(1920,512,3,2);
        change(1920,512,1,2);
        change(1920,300,5,1);
    }
    change(1920,300,2,0,false);
    change(2208,300);     // older host, new canvas, still HEVC
    change(2208,300,5,0);
    change(2208,300,3,0);
    change(1920,227,1,0);
    change(1920,20);
    change(1920,1000);
    change(1920,1001,0,0,false);
    change(1936,120,0,0,false);
    for (const auto r:aadt_profile::sizes) if (r>1920) change(r,300);
    if (queue) {
        // Wingman-style packed textures from new games. Resume the original
        // four independent swapchains again on the following switch.
        change(3120,300,1,0,true,true);
        change(5184,300,1,0,true,true);
    }
    change(1728,600,3,1);
    std::printf("PASS live VID4 %s, eight tiers, AVC/HEVC P1/P3/P5, bitrate, ACK barrier, pending draw, rollback, unchanged swap sets\n",
                square?"square":"tall");
}

void testGpu(pvr::Provider& provider,Host& host,Mapping& mapping,const std::filesystem::path& output,bool quad) {
    auto &slot=*mapping.slot;
    auto &h=slot.header;
    slot.aux_cap=pvr1::aux1;
    if (host.hmd->Activate(0)!=VRInitError_None) {
        std::fprintf(stderr,"Backend %u activation failed: 0x%08x\n",slot.encoder_request,slot.encoder_error);
        throw std::runtime_error("driver activation");
    }
    require(!slot.encoder_error && slot.encoder_active==slot.encoder_request,"wrong active hardware backend");
    require(host.direct && host.adapter && host.transforms,"properties");
    require(pvr1::Atomic(slot.applied.tag).load()==pvr1::xrf1 &&
            slot.applied.eyes==slot.request.eyes && slot.owner==GetCurrentProcessId(),"XRF1 receipt");
    auto *display=static_cast<IVRDisplayComponent*>(host.hmd->GetComponent(IVRDisplayComponent_Version));
    auto *direct=static_cast<Direct*>(host.hmd->GetComponent(IVRDriverDirectModeComponent_Version));
    require(display && direct,"display interfaces");
    uint32_t w=0,y=0;
    display->GetRecommendedRenderTargetSize(&w,&y);
    const auto& video=pvr1::video_config(slot);
    const auto caps=pvr1::Atomic(slot.video_control.capability).load();
    if (video.aadt()) { gpuAv1=(caps&4u)!=0; hevc10=(caps&8u)!=0; av110=(caps&16u)!=0; }
    require((caps&~60u)==(video.aadt()?3u:0u),"control capability");
    const bool testLive=video.avc() && video.preset==1 && video.render_width==1728;
    const bool expectGaze=video.openVrGaze() && host.inputAvailable;
    require(host.gazeCreated==expectGaze && host.gazeAdvertised==expectGaze,"HMD eye tracking availability");
    require(w==video.render_width && y==video.render_height,"per-eye render target");
    uint32_t x0=0,y0=0;
    display->GetEyeOutputViewport(Eye_Right,&x0,&y0,&w,&y);
    require(x0==video.render_width && !y0 && w==x0 && y==video.render_height,"right viewport");
    int32_t left=0,top=0;
    display->GetWindowBounds(&left,&top,&w,&y);
    require(!left && !top && w==video.render_width*2 && y==video.render_height,"window size");
    float l=0,r=0,t=0,b=0;
    display->GetProjectionRaw(Eye_Left,&l,&r,&t,&b);
    require(l==-1.2f && r==1.f && t==-.9f && b==1.1f,"projection signs");
    require(host.xrSets==quad,"unexpected XR texture-set advertisement");
    psvrp_quad::Mapping link;
    require(link.connect(GetCurrentProcessId(),false)==quad,"unexpected quad queue availability");
    Compositor scene(*direct,host.adapter,video);
    if (quad) {
        require(pvr1::Atomic(link.data->signature).load()==psvrp_quad::signature &&
                link.data->owner==GetCurrentProcessId(),"quad signature/owner");
        checkStereoTextures(*direct,scene.dev.Get());
    }
    std::ofstream file(output,std::ios::binary);
    require(file.good(),"cannot create test stream");
    std::ofstream rightEye;
    if (video.aadt()) {
        const auto name=output.stem().wstring();
        require(name.ends_with(L"-left"),"invalid AADT output path");
        rightEye.open(output.parent_path()/(name.substr(0,name.size()-5)+L"-right"+output.extension().wstring()),
                      std::ios::binary);
        require(rightEye.good(),"cannot create right eye stream");
    }
    const unsigned request=video.aadt()?6:20;
    auto frames=testAmf?80u:(video.dynamic()?10u:h.fps+1);
    std::vector<uint32_t> pairTimes;
    psvrp_quad::Frame quadFrame{};
    for (unsigned id=1;id<=frames;++id) {
        const float x=float(id)/1024;
        mapping.pose(id,x);
        waitUntil([&] {
            provider.RunFrame();
            return host.pose.poseIsValid && host.pose.vecPosition[0]==x;
        },"no matching tracked pose");
        require(host.present==host.inputAvailable,"proximity should track a fresh pose");
        for (auto& eye:scene.layer) eye.mHmdPose.m[0][3]=x;
        // Exercise the same live control changes as the core between ACKs.
        // Keep the original gaze and quad checks active with hysteresis on.
        const bool compact=video.aadt() && (id==2 || id==3);
        pvr1::Atomic(slot.lab_control).store(compact ? 1u|(1u<<8) : 0u);
        if (id==request) pvr1::Atomic(slot.request_idr).store(1);
        const bool inset=quad && id<=2;
        if(inset || (quad && video.aadt() && id==3)) submitQuad(*direct,scene,*link.data,id,quadFrame);
        else direct->SubmitLayer(scene.layer);
        // A later gaze arrives after Present, possibly before encode completion.
        // The outgoing access unit must retain the earlier snapshot.
        const auto phase=id%5;
        mapping.gaze(phase==0?0:id,phase==2?.6f:phase==3?-.6f:0.f,phase==4);
        direct->Present(reinterpret_cast<SharedTextureHandle_t>(scene.syncHandle));
        mapping.gaze(id+100,.6f);
        direct->PostPresent(nullptr);
        waitUntil([&]{return pvr1::Atomic(h.frame_seq).load()==2*id;},"no encoded frame");
        require(!slot.video_control.frame_config_id,"startup frame config ID");
        require(slot.opaque_seq==(compact ? 2*id-1 : 0u),"AUX1 on/off sequence");
        if (testAmf) pairTimes.push_back(h.encode_us);
        require(h.width==video.video_width && h.height==video.video_height && h.length && h.length<=pvr1::max_hevc,"video metadata");
        require(h.pose_id==id && h.frame_pose[0]==x && h.frame_pose[7]==.064f,"pose/frame pairing");
        require(!slot.live_depth && slot.focus_flags==unsigned(!video.dynamic()),"packing flags");
        const bool tracked=video.dynamic() && video.eyeTracking() && phase>0 && phase<4;
        // The first two frames use fixed and tracked insets respectively.
        // All later stereo frames, even with fresh gaze, must clear the mode.
        require(h.quad_mode==(inset?id:0u),"published quad mode does not match the encoded source");
        if(inset) {
            if (video.aadt()) checkQuadFocus(slot,video.tier(),id);
            else require(h.focus_ns==(id==1?0:1234567+id) && h.left.x==1440 && slot.right.x==(id==1?1440u:1368u) &&
                         h.left.y==1332 && slot.right.y==1332,"quad metadata lost to a later gaze");
            require(!link.data->aborted && !link.data->locked,"quad draw gate not released");
            if (quadFrame.fence) require(link.data->frames[id].read>0,"D3D11 read fence not signaled");
        } else if(video.aadt()) {
            const auto tier=video.tier();
            const auto edge=phase==2?tier.first:tier.last;
            const bool extreme=tracked && phase!=1;
            require(h.focus_ns==(tracked?0x1200000000ULL+id:0) && h.left.x==(extreme?edge:tier.snap(1.2f/2.2f)) &&
                    slot.right.x==(extreme?edge:tier.snap(1.f/2.2f)) && h.left.y==tier.snap(.55f) &&
                    slot.right.y==h.left.y,"AADT focus mismatch");
        } else {
            require(h.focus_ns==(tracked?0x1200000000ULL+id:0),"same-frame gaze time or expired gaze");
            const auto expected=phase==2?0u:2880u;
            require(h.left.x==(tracked?(phase==1?1620:expected):1440) &&
                    slot.right.x==(tracked?(phase==1?1260:expected):1440) &&
                    h.left.y==(tracked?1512u:1332u) && slot.right.y==h.left.y,"same-frame eye regions");
        }
        std::span<const uint8_t> first(slot.hevc,h.length),second;
        if (video.aadt()) {
            require(pvr1::video_pair(first,video.av1()),"invalid AADT pair");
            uint32_t size;
            std::memcpy(&size,slot.hevc+h.length-4,4);
            second=first.subspan(size,h.length-size-4);
            first=first.first(size);
            rightEye.write(reinterpret_cast<const char*>(second.data()),second.size());
            require(rightEye.good(),"cannot write right eye");
        }
        if (id==1 || id==request || id==h.fps+1) {
            checkKey(first,video.avc(),video.av1());
            if (video.aadt()) checkKey(second,video.avc(),video.av1());
            require(!pvr1::Atomic(slot.request_idr).load(),"unconsumed IDR request");
            for (size_t i=0;i<pvr1::aux_bytes;i+=2)
                require(slot.aux[i]==255 && slot.aux[i+1]==0,"opaque RG8");
        }
        file.write(reinterpret_cast<const char*>(first.data()),first.size());
        require(file.good(),"cannot write test stream");
        if (!testLive || id!=frames) pvr1::Atomic(h.ack).store(2*id);
    }
    if (!pairTimes.empty()) {
        std::sort(pairTimes.begin(),pairTimes.end());
        std::printf("AMF dual %s %ux%u per eye, %zu pairs, compositor enqueue to AU pair ms p50=%.3f p95=%.3f\n",
                    video.avc()?"AVC":"HEVC",video.video_width,video.video_height,pairTimes.size(),
                    pairTimes[(pairTimes.size()-1)/2]/1000.,pairTimes[(pairTimes.size()*95-1)/100]/1000.);
    }
    if (testLive) testVideoChanges(provider,host,mapping,*display,*direct,scene,frames,link.data,quadFrame);
    if (expectGaze) {
        // World-space gaze points straight ahead. A rotated head must see a
        // different target in its own frame, independent of world position.
        mapping.pose(frames+1,.25f,-.25f);
        mapping.gaze(frames+201,0);
        auto before=host.gazeReports;
        waitUntil([&] {
            provider.RunFrame();
            return host.pose.vecPosition[0]==.25 && host.gazeReports>before;
        },"missing eye tracking update");
        const auto& g=host.gaze;
        require(g.bActive && g.bValid && g.bTracked,"fresh gaze not tracked");
        const float dx=g.vGazeTarget.v[0]-g.vGazeOrigin.v[0];
        const float dy=g.vGazeTarget.v[1]-g.vGazeOrigin.v[1];
        const float dz=g.vGazeTarget.v[2]-g.vGazeOrigin.v[2];
        const float length=std::sqrt(dx*dx+dy*dy+dz*dz);
        require(length>0 && std::abs(dx/length+.5f*std::sqrt(.9375f))<1e-4f &&
                std::abs(dy/length)<1e-4f && std::abs(dz/length+.875f)<1e-4f,"HMD-local gaze ray");
        before=host.gazeReports;
        mapping.gaze(frames+202,0,true);
        waitUntil([&] {
            provider.RunFrame();
            return host.gazeReports>before;
        },"missing gaze expiry update");
        require(host.pose.poseIsValid && !g.bActive && !g.bValid && !g.bTracked,"expired gaze reported as tracked");
    } else require(!host.gazeReports,"gaze published without an eye component");
    Sleep(270);
    provider.RunFrame();
    require(!host.pose.poseIsValid,"stale sample retained");
    require(!host.present,"presence retained after pose timeout");
    pvr1::Atomic(slot.quit_pid).store(GetCurrentProcessId()+1);
    provider.RunFrame();
    require(!host.quitRequests,"shutdown requested for foreign PID");
    pvr1::Atomic(slot.quit_pid).store(GetCurrentProcessId());
    provider.RunFrame();
    provider.RunFrame();
    require(host.quitRequests==1 && !pvr1::Atomic(slot.quit_pid).load(),"shutdown must be delivered once");
    direct->DestroyAllSwapTextureSets(GetCurrentProcessId());
    host.hmd->Deactivate();
    require(!pvr1::Atomic(slot.video_control.capability).load(),"control available after deactivation");
    if (quad) {
        require(!pvr1::Atomic(link.data->signature).load(),"quad queue survived deactivation");
        std::puts("PASS encoded quad modes 1 (fixed), 2 (tracked), 0 (stereo fallback)");
    }
    std::printf("PASS P%u %ux%u, %u tracked frames, separate D3D11 device, %s, %s, RG8, tracking loss\n",
                video.preset,video.video_width,video.video_height,frames,
                video.planar()?(video.av1()?(video.tenBit()?"planar AV1 10-bit":"planar AV1"):
                                 (video.tenBit()?"planar HEVC10":"planar HEVC")):video.tenBit()?(video.av1()?"dual AV1 10-bit":"dual HEVC10"):
                video.av1()?"dual AV1":video.aadt()?(video.avc()?"dual AVC":"dual HEVC"):"HEVC",
                video.dynamic()?"gaze + fallback":"uniform IDR 1/20/91");
}
} // namespace

static void testProfile(pvr1::VideoConfig profile, const std::filesystem::path& output,bool inputAvailable=true,bool quad=false) {
    Host host;
    host.inputAvailable=inputAvailable;
    Mapping mapping(profile);
    mapping.slot->encoder_request=uint32_t(testAmf?pvr::Backend::Amf:pvr::Backend::Nvenc);
    pvr::Provider provider(mapping.name.c_str());
    require(provider.Init(&host)==VRInitError_Driver_Failed && !host.hmd,"accepted missing XRF1");
    auto& o=mapping.slot->request;
    o.eyes[0]={-1.2f,1,1.1f,-.9f,-.032f,0,0,0,0,0,1};
    o.eyes[1]={-1,1.2f,1.1f,-.9f,.032f,0,0,0,0,0,1};
    pvr1::Atomic(o.tag).store(pvr1::xrf1);
    require(provider.Init(&host)==VRInitError_None && host.hmd,"HMD registration");
    require(!mapping.slot->applied.tag,"early receipt");
    std::puts("PASS DLL factory + isolated mock OpenVR host (no SteamVR)");
    if (!output.empty()) testGpu(provider,host,mapping,output,quad);
    provider.Cleanup();
}

static void checkSlowDashboard() {
    using namespace std::chrono;
    const auto now=pvr::Steady::now();
    pvr::Submission s{};
    s.start=now-milliseconds(22);
    require(!s.timely(now,now,90),"slow game frame missed refresh deadline");
    require(s.timely(now,now-milliseconds(110),90),"starved encoder must recover");
    s.systemOnly=true;
    require(s.timely(now,now,90),"dashboard can take more than one interval");
    s.start=now-milliseconds(101);
    require(!s.timely(now,now-seconds(2),90),"stale menu frame cannot be recycled");
}

int wmain(int argc,wchar_t** argv) {
    try {
        checkSlowDashboard();
        checkBeamWidth();
        testAmf=argc==4 && std::wstring_view(argv[3])==L"--amf";
        require(argc==2 || argc==3 || testAmf,"expected driver DLL and optional GPU test output path [--amf]");
        checkFactory(argv[1]);
        for (const auto key:psvrp::controllers::serialKeys) SetEnvironmentVariableW(key,nullptr);
        for (const auto key:psvrp::controllers::profileKeys) SetEnvironmentVariableW(key,nullptr);
        checkHands();
        checkHands(true);
        checkProjectionSwitch();
        checkStandby(aadtProfile);
        checkStandby({960,888,720,336,750,250,1,3});
        checkQuadPublication();
        checkNarrowPublication();
        checkAadtPublication();
        constexpr pvr1::VideoConfig quadProfile{960,888,720,336,750,250,1,1};
        // Only this standalone test process changes its own environment.
        const auto optIn=[](const wchar_t* text) {
            require(SetEnvironmentVariableW(L"PSVRP_QUAD_VIEWS",text)!=0,"set test switch");
        };
        for(const wchar_t* value:{L"0",L"true",L"01",L"1 ",L" 1",L""}) {
            optIn(value);
            require(!psvrp_quad::requested(quadProfile),"nonliteral session switch");
        }
        optIn(L"1");
        require(psvrp_quad::requested(quadProfile) && !psvrp_quad::requested(pvr1::default_video),
                "quad requires opt-in and dynamic sampling");
        require(!psvrp_quad::requested({7680,7104,4448,2056,1000,250,1,7}),
                "quad requested for narrow layout");
        require(psvrp_quad::requested(aadtProfile),"quad missing for AADT");
        optIn(nullptr);
        require(!psvrp_quad::requested(quadProfile) && !psvrp_quad::requested(aadtProfile),"quad default must be off");
        std::filesystem::path output=argc>=3?argv[2]:L"";
        if (testAmf) {
            pvr1::VideoConfig pair{1728,1728,896,1408,1000,600,1,11};
            testProfile(pair,output.parent_path()/"amf-1728-left.h264");
            pair.input_flags=27;
            testProfile(pair,output.parent_path()/"amf-1728-left.h265");
            pair=aadtProfile;
            testProfile(pair,output.parent_path()/"amf-5184-left.h264");
            pair.input_flags=27;
            testProfile(pair,output.parent_path()/"amf-5184-left.h265");
            return 0;
        }
        testProfile({},output); // legacy zero-filled extension
        if (argc==3) {
            for (const auto r:aadt_profile::sizes) {
                const auto t=aadt_profile::profile(r);
                pvr1::VideoConfig pair{r,r,t.width,t.height,1000,t.outer,1,11};
                const auto prefix=L"aadt-"+std::to_wstring(r);
                const auto tall=r==5184?L"legend-left.h264":prefix+L"-left.h264";
                const auto square=r==5184?L"aadt-square-left.h264":prefix+L"-square-left.h264";
                testProfile(pair,output.parent_path()/tall);
                pair.video_height=t.width;
                testProfile(pair,output.parent_path()/square);
            }
            testProfile({2592,2592,4032,1984,1000,600,1,107},output.parent_path()/"planar8-left.h265");
            if (gpuAv1)
                testProfile({2592,2592,4032,1984,1000,600,1,123},output.parent_path()/"planar8-left.obu");
            if (av110)
                testProfile({2592,2592,4032,1984,1000,600,1,139},output.parent_path()/"planar10-left.obu");
            if (hevc10) {
                testProfile({2592,2592,1344,1984,1000,600,1,59},output.parent_path()/"main10-left.h265");
                testProfile({2592,2592,4032,1984,1000,600,1,91},output.parent_path()/"planar-left.h265");
            }
            if (av110)
                testProfile({2592,2592,1344,1984,1000,600,1,75},output.parent_path()/"main10-left.obu");
            for (uint32_t preset:{1u,3u,5u}) {
                auto pair=aadtProfile;
                pair.preset=preset;
                const auto prefix=preset==1?L"legend":L"legend-p"+std::to_wstring(preset);
                if (preset!=1) testProfile(pair,output.parent_path()/(prefix+L"-left.h264"));
                pair.input_flags=27;
                testProfile(pair,output.parent_path()/(prefix+L"-left.h265"));
                if (gpuAv1) {
                    pair.input_flags=43;
                    testProfile(pair,output.parent_path()/(prefix+L"-left.obu"));
                }
            }
            testProfile({2560,2368,2240,1040,1000,250,3,3},output.parent_path()/"gaze-p3.h265");
            testProfile({960,888,720,336,750,250,5,1},output.parent_path()/"gaze-p5.h265");
            testProfile({960,888,720,336,750,250,5,0},output.parent_path()/"fixed-center.h265");
            testProfile({960,888,720,336,750,250,5,3},output.parent_path()/"gaze-without-input.h265",false);
            testProfile({960,888,1920,888,1000,1000,1,3},output.parent_path()/"uniform-eyes.h265");
            testProfile({4800,4440,5040,2328,870,410,1,3},output.parent_path()/"gaze-125.h265");
            optIn(L"1");
            testProfile(quadProfile,output.parent_path()/"quad.h265",true,true);
            testProfile({1728,1728,896,1408,1000,600,1,11},output.parent_path()/"quad-1728-left.h264",true,true);
            auto hevc=aadtProfile;
            hevc.input_flags=27;
            testProfile(hevc,output.parent_path()/"quad-5184-left.h265",true,true);
        }
        return 0;
    } catch (const std::exception& e) {
        std::fprintf(stderr,"Driver test failed: %s\n",e.what());
        return 1;
    }
}
