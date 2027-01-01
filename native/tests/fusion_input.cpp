#include "../lighthouse-proxy/fusion_input.h"
#include "controllers/index.h"
#include <cstdio>
#include <cstring>
#include <functional>
#include <limits>
#include <map>
#include <stdexcept>
#include <string>
#include <thread>
#include <utility>

namespace {
using namespace vr;
using psvrp::lighthouse::FusionInput;
using psvrp::controllers::Component;
using psvrp::controllers::InputLayout;
using psvrp::controllers::Kind;
using psvrp::controllers::Role;
constexpr auto& indexInputs=psvrp::controllers::index.inputs;
constexpr PropertyContainerHandle_t left=0x100000001ULL,right=left+1,other=left+2;

void check(bool ok,const char* message) {
    if (!ok) throw std::runtime_error(message);
}

struct Fake final : IVRDriverInput {
    std::map<std::pair<uint64_t,std::string>,uint64_t> paths;
    std::map<uint64_t,float> values;
    std::map<uint64_t,EVRSkeletalTrackingLevel> tracking;
    std::map<std::pair<uint64_t,int>,float> skeletons;
    std::map<std::pair<uint64_t,int>,std::array<VRBoneTransform_t,31>> poses;
    std::vector<std::pair<uint64_t,float>> history;
    std::function<void()> reenter;
    const VREyeTrackingData_t* eyes{};
    double lastOffset{};
    uint64_t next=0x200000000ULL;

    EVRInputError create(uint64_t p,const char* name,uint64_t* handle) {
        if (!paths.emplace(std::make_pair(p,name),++next).second) return VRInputError_NameNotFound;
        *handle=next;
        return VRInputError_None;
    }
    EVRInputError CreateBooleanComponent(uint64_t p,const char* name,uint64_t* h) override {
        return create(p,name,h);
    }
    EVRInputError UpdateBooleanComponent(uint64_t h,bool value,double offset) override {
        history.emplace_back(h,float(value));
        values[h]=float(value);
        lastOffset=offset;
        if (reenter) std::exchange(reenter,{})();
        return VRInputError_None;
    }
    EVRInputError CreateScalarComponent(uint64_t p,const char* name,uint64_t* h,
                                       EVRScalarType type,EVRScalarUnits units) override {
        const std::string_view path=name;
        const bool axis=path.ends_with("/x") || path.ends_with("/y");
        check(type==VRScalarType_Absolute && (units==VRScalarUnits_NormalizedTwoSided)==axis,"axis type");
        return create(p,name,h);
    }
    EVRInputError UpdateScalarComponent(uint64_t h,float value,double offset) override {
        values[h]=value;
        lastOffset=offset;
        if (reenter) std::exchange(reenter,{})();
        return VRInputError_None;
    }
    EVRInputError CreateHapticComponent(uint64_t p,const char* name,uint64_t* h) override {
        return create(p,name,h);
    }
    EVRInputError CreateSkeletonComponent(uint64_t p,const char* name,const char* path,const char* base,
        EVRSkeletalTrackingLevel level,const VRBoneTransform_t*,uint32_t,uint64_t* h) override {
        if (p==left || p==right) {
            check(std::string_view(base)=="/pose/raw","skeleton root");
            check(std::string_view(path)==(p==left?"/skeleton/hand/left":"/skeleton/hand/right"),"side");
            tracking[p]=level;
        }
        return create(p,name,h);
    }
    EVRInputError UpdateSkeletonComponent(uint64_t h,EVRSkeletalMotionRange range,
                                          const VRBoneTransform_t* bones,uint32_t count) override {
        check(count==31,"bone count");
        skeletons[{h,range}]=bones[30].position.v[0];
        std::copy_n(bones,31,poses[{h,range}].begin());
        return VRInputError_None;
    }
    EVRInputError CreatePoseComponent(uint64_t p,const char* name,uint64_t* h) override {return create(p,name,h);}
    EVRInputError UpdatePoseComponent(uint64_t,const HmdMatrix34_t*,double) override {return VRInputError_NoData;}
    EVRInputError CreateEyeTrackingComponent(uint64_t p,const char* name,uint64_t* h) override {return create(p,name,h);}
    EVRInputError UpdateEyeTrackingComponent(uint64_t,const VREyeTrackingData_t* payload,double) override {
        eyes=payload;
        return VRInputError_None;
    }
};

void controllerLayouts() {
    // Static backing storage, as for the built-in profiles. The left
    // controller has no stick, haptic or physical skeleton data.
    static constexpr Component simple[]{
        {"/input/lever/value",Kind::Scalar,.4f,Role::Trigger},
        {"/input/menu/click",Kind::Button,0},
    };
    static constexpr Component axes[]{
        {"/input/pad/y",Kind::Axis,.25f,Role::StickY},
        {"/input/lever/value",Kind::Scalar},
        {"/input/pad/x",Kind::Axis,.25f,Role::StickX},
        {"/input/fire/click",Kind::Button,0,Role::Trigger},
    };
    static constexpr InputLayout basic{simple,VRSkeletalTracking_Estimated,nullptr,.8f,.3f};
    static constexpr InputLayout advanced{axes,VRSkeletalTracking_Full,"/output/buzz",.5f,.2f};
    static_assert(basic.valid() && advanced.valid());
    Fake host,old;
    FusionInput input;
    input.configure(&host);
    auto* legacy=input.legacy(&old);
    static constexpr Component badPath[]{{nullptr,Kind::Button}};
    static constexpr Component reserved[]{{"/input/skeleton/left",Kind::Scalar}};
    static constexpr Component duplicate[]{simple[1],simple[1]};
    static constexpr Component loneAxis[]{axes[0]};
    auto invalid=basic;
    invalid.components=badPath;
    check(!input.activate(0,left,3,invalid),"missing component path");
    invalid.components=reserved;
    check(!input.activate(0,left,3,invalid),"reserved skeleton path");
    invalid.components=duplicate;
    check(!input.activate(0,left,3,invalid),"duplicate component path");
    invalid.components=loneAxis;
    check(!input.activate(0,left,3,invalid),"one stick axis");
    invalid=basic;
    invalid.haptic="/input/buzz";
    check(!input.activate(0,left,3,invalid) && host.paths.empty(),"reject malformed layouts before registration");

    auto layout=basic;
    check(input.activate(0,left,3,layout),"small layout");
    layout=advanced;
    check(input.activate(1,right,8,layout),"independent layout");
    check(host.paths.size()==9 && host.tracking.at(left)==VRSkeletalTracking_Estimated &&
          host.tracking.at(right)==VRSkeletalTracking_Full,"per-hand registration and tracking levels");
    uint64_t lever{},buzz{},unused{};
    check(!legacy->CreateScalarComponent(left,"/input/lever/value",&lever,VRScalarType_Absolute,
              VRScalarUnits_NormalizedOneSided) && lever==host.paths.at({left,"/input/lever/value"}) &&
          !legacy->CreateHapticComponent(right,"/output/buzz",&buzz) &&
          buzz==host.paths.at({right,"/output/buzz"}) && old.paths.empty(),"reuse custom paths");
    check(input.CreateBooleanComponent(left,"/input/lever/value",&unused)==VRInputError_WrongType &&
          input.CreateBooleanComponent(left,nullptr,&unused)==VRInputError_InvalidParam,
          "malformed backend registrations");
    input.joystick(0,.6f,.9f);
    check(host.values.empty(),"no substitute stick on a controller with no axes");
    input.joystick(1,-.2f,.7f);
    check(host.values.size()==2 && host.values.at(host.paths.at({right,"/input/pad/x"}))==-.2f &&
          host.values.at(host.paths.at({right,"/input/pad/y"}))==.7f,"stick roles independent of path and order");

    VRBoneTransform_t bones[31]{};
    bones[30].position.v[0]=.5f;
    const auto skeleton=host.paths.at({left,"/input/skeleton/left"});
    check(input.optical(0,bones) && host.skeletons.at({skeleton,0})==.5f &&
          host.skeletons.at({skeleton,1})==.5f,"optical skeleton without physical skeleton or haptic");
    host.skeletons.clear();
    legacy->UpdateScalarComponent(lever,.4f,0);
    check(!input.pressed(0),"custom pickup threshold is strict");
    legacy->UpdateScalarComponent(lever,.79f,0);
    check(input.pressed(0) && !input.trigger(0).down,"pickup and click thresholds differ");
    input.select(0,true);
    check(host.values.at(lever)==.79f && host.skeletons.size()==2 && host.skeletons.at({skeleton,0})!=.5f &&
          host.skeletons.at({skeleton,1})!=.5f && !input.optical(0,bones),"replace stale optical pose on takeover");
    legacy->UpdateScalarComponent(lever,.8f,0);
    check(input.trigger(0).down && input.trigger(0).sequence==1,"custom trigger press");
    input.UpdateScalarComponent(lever,.31f,0);
    check(input.trigger(0).down,"custom trigger hysteresis");
    input.UpdateScalarComponent(lever,.3f,0);
    check(!input.trigger(0).down && input.trigger(0).sequence==1,"custom trigger release");
    input.UpdateScalarComponent(host.paths.at({right,"/input/lever/value"}),1.f,0);
    check(!input.trigger(1).down && !input.pressed(1),"same path has no trigger role on other side");
    input.UpdateBooleanComponent(host.paths.at({right,"/input/fire/click"}),true,0);
    check(input.trigger(1).down && input.trigger(1).sequence==2,"digital-only trigger");
    VREvent_t event{};
    event.eventType=VREvent_Input_HapticVibration;
    event.trackedDeviceIndex=3;
    check(!input.allowHaptic(event),"no haptic on basic controller");
    event.data.hapticVibration={right,buzz,.05f,100.f,.25f};
    check(!input.allowHaptic(event),"custom haptic suppressed during hand tracking");
    input.select(1,true);
    check(input.allowHaptic(event) && host.skeletons.size()==2,"custom haptic restored, no estimates for Full");
}

void estimatedSkeleton() {
    Fake host;
    FusionInput input;
    input.configure(&host);
    constexpr InputLayout layout{{},VRSkeletalTracking_Estimated,nullptr,.7f,.4f};
    constexpr psvrp::controllers::Grip grip{-.015,.009,.047};
    check(input.activate(0,left,3,layout,grip) &&
          input.activate(1,right,8,layout,{-grip[0],grip[1],grip[2]}),"estimated activation");
    const auto l=host.paths.at({left,"/input/skeleton/left"});
    const auto r=host.paths.at({right,"/input/skeleton/right"});
    VRBoneTransform_t optical[31]{};
    optical[30].position.v[0]=.7f;
    check(input.optical(0,optical) && input.optical(1,optical),"initial optical poses");
    input.select(0,true);
    check(host.skeletons.at({r,0})==.7f,"left handoff changed right hand");
    input.select(1,true);
    const auto leftPose=host.poses.at({l,0}),rightPose=host.poses.at({r,0});
    const auto same=[](const auto& a,const auto& b) {
        return !std::memcmp(a.data(),b.data(),sizeof(VRBoneTransform_t)*31);
    };
    check(same(leftPose,host.poses.at({l,1})) && same(rightPose,host.poses.at({r,1})),
          "estimated skeleton must replace both ranges");
    for (const auto* pose:{&leftPose,&rightPose}) for (int i=0;i<31;++i) {
        const auto& b=(*pose)[i];
        const auto& q=b.orientation;
        const auto* p=b.position.v;
        const float length2=p[0]*p[0]+p[1]*p[1]+p[2]*p[2];
        const float norm=q.w*q.w+q.x*q.x+q.y*q.y+q.z*q.z;
        check(std::abs(norm-1.f)<1e-5f && p[3]==1.f && (i?length2>1e-5f && length2<.04f:length2==0),
              "finite normalized estimated skeleton with nonzero segments");
    }
    const auto* wrist=leftPose[1].position.v;
    check(std::abs(wrist[0]-(grip[0]-.026))<1e-6 && std::abs(wrist[1]-grip[1])<1e-6 &&
          std::abs(wrist[2]-(grip[2]+.060))<1e-6,"grip offset in controller coordinates");
    for (int i:{1,26,27,28,29,30}) {
        const auto* a=leftPose[i].position.v;
        const auto* b=rightPose[i].position.v;
        check(std::abs(a[0]+b[0])<1e-6f && std::abs(a[1]-b[1])<1e-6f && std::abs(a[2]-b[2])<1e-6f,
              "mirrored wrist and auxiliary joints");
    }
    for (int i:{3,4,5,8,9,10,13,14,15,18,19,20,23,24,25})
        check(leftPose[i].position.v[0]>.005f && rightPose[i].position.v[0]<-.005f,
              "OpenVR finger bones point along the correct local axis");

    auto real=leftPose;
    real[30].position.v[0]=.4f;
    input.UpdateSkeletonComponent(l,VRSkeletalMotionRange_WithController,real.data(),31);
    check(same(host.poses.at({l,0}),real) && same(host.poses.at({l,1}),leftPose),"real range wins immediately");
    input.select(0,false);
    check(input.optical(0,optical) && host.skeletons.at({l,0})==.7f,"optical regained both ranges");
    input.select(0,true);
    check(same(host.poses.at({l,0}),real) && same(host.poses.at({l,1}),leftPose),
          "cached real range wins and missing range resets");
    input.disconnect(0);
    check(input.optical(0,optical),"optical after disconnect");
    input.select(0,true);
    check(same(host.poses.at({l,0}),leftPose) && same(host.poses.at({l,1}),leftPose),
          "new connection must not inherit old physical or optical gestures");
}

void laserTrigger() {
    Fake host;
    FusionInput input;
    input.configure(&host);
    check(input.activate(0,left,3,indexInputs) && input.activate(1,right,8,indexInputs),"laser activation");
    const auto axis=host.paths.at({left,"/input/trigger/value"});
    const auto click=host.paths.at({left,"/input/trigger/click"});
    const auto otherClick=host.paths.at({right,"/input/trigger/click"});
    auto expect=[&](int side,bool down,uint64_t sequence) {
        const FusionInput::Trigger t=input.trigger(side);
        check(t.down==down && t.sequence==sequence,"laser trigger state");
    };

    input.select(0,true);
    input.select(1,true);
    input.UpdateBooleanComponent(host.paths.at({left,"/input/trigger/touch"}),true,0);
    input.UpdateBooleanComponent(host.paths.at({right,"/input/a/click"}),true,0);
    check(input.buttonState()==0x80018000u,"only right A clicked, left trigger touch is not a press");
    input.UpdateScalarComponent(axis,.64f,-.012);
    check(input.pressed(0) && host.values.at(axis)==.64f && host.lastOffset==-.012,
          "ordinary input unchanged below laser switch threshold");
    expect(0,false,0);
    expect(1,false,0);

    input.UpdateScalarComponent(axis,.65f,0);
    expect(0,true,1);
    input.UpdateBooleanComponent(click,true,-.003);
    check(input.buttonState()==0x80018004u,"two independent physical click masks");
    check(host.values.at(click)==1 && host.lastOffset==-.003,"click forwarded independently of analog");
    input.UpdateScalarComponent(axis,1.f,0);
    input.UpdateBooleanComponent(click,false,0);
    check(input.buttonState()==0x80018000u,"analog trigger pressure does not retain click");
    input.UpdateScalarComponent(axis,.61f,0);
    expect(0,true,1);
    input.UpdateBooleanComponent(otherClick,true,0);
    input.UpdateBooleanComponent(otherClick,false,0);
    expect(1,false,2); // A pulse shorter than one HMD frame is still observable.
    input.UpdateScalarComponent(axis,.60f,0);
    expect(0,false,1);
    input.UpdateBooleanComponent(click,true,0);
    input.UpdateScalarComponent(axis,.90f,0);
    input.UpdateScalarComponent(axis,.02f,0);
    expect(0,true,3); // Digital and analog reports can also arrive in the opposite order.
    input.UpdateBooleanComponent(click,false,0);
    expect(0,false,3);

    input.select(0,false);
    input.onPress(&input,[](void* ctx,int side) {
        auto& source=*static_cast<FusionInput*>(ctx);
        check(source.trigger(side).down,"laser edge visible before pickup");
        source.select(side,true);
    });
    input.UpdateScalarComponent(axis,.8f,0);
    expect(0,true,4); // Replaying the cached scalar must not generate a second edge.
    input.disconnect(0);
    expect(0,false,0);
    expect(1,false,2);
    input.UpdateBooleanComponent(otherClick,true,0);
    expect(1,true,5);
    input.deactivate(1);
    expect(1,false,0);
    input.UpdateBooleanComponent(click,true,0);
    expect(0,true,6);
}

void opticalSticks() {
    Fake host,old;
    FusionInput input;
    input.configure(&host);
    input.joystick(0,1,-1);
    check(host.values.empty(),"no stick before activation");
    check(input.activate(0,left,3,indexInputs) && input.activate(1,right,8,indexInputs),"stick activation");
    auto* legacy=input.legacy(&old);
    const auto lx=host.paths.at({left,"/input/thumbstick/x"});
    const auto ly=host.paths.at({left,"/input/thumbstick/y"});
    const auto rx=host.paths.at({right,"/input/thumbstick/x"});
    const auto ry=host.paths.at({right,"/input/thumbstick/y"});
    const auto touch=host.paths.at({left,"/input/thumbstick/touch"});
    const auto click=host.paths.at({left,"/input/thumbstick/click"});
    auto expect=[&](float x,float y,float u,float v) {
        check(host.values.at(lx)==x && host.values.at(ly)==y &&
              host.values.at(rx)==u && host.values.at(ry)==v,"independent thumbstick vectors");
    };
    input.onPress(&input,[](void* ctx,int side) {
        auto& source=*static_cast<FusionInput*>(ctx);
        check(source.pressed(side),"only physical axes trigger pickup");
        source.select(side,true);
    });
    legacy->UpdateScalarComponent(lx,.1f,0);
    input.UpdateScalarComponent(ly,-.08f,0);
    input.UpdateBooleanComponent(touch,true,0);
    input.joystick(0,-1,.5f);
    input.joystick(1,.75f,-1);
    expect(-1,.5f,.75f,-1);
    check(host.values.size()==4 && host.history.empty() && old.values.empty() &&
          !input.pressed(0) && !input.pressed(1),"optical sticks emit only position");

    input.select(0,true);
    input.joystick(0,1,1);
    expect(.1f,-.08f,.75f,-1);
    check(host.values.at(touch) && !host.values.at(click),"real touch restored without click");
    input.select(0,false);
    expect(0,0,.75f,-1);
    check(!host.values.at(touch),"real touch cleared on handoff");
    input.joystick(0,.3f,.9f);
    legacy->UpdateScalarComponent(lx,-.85f,0);
    expect(-.85f,-.08f,.75f,-1);
    check(input.pressed(0),"real stick can still take over");
    input.disconnect(0);
    expect(0,0,.75f,-1);
    input.joystick(0,1,1);
    input.disconnect(0);
    expect(1,1,.75f,-1);
    input.select(0,true);
    expect(0,0,.75f,-1);
    check(!input.pressed(0) && !host.values.at(touch),"disconnected physical cache cleared");
    input.select(0,false);

    input.joystick(1,0,0);
    expect(0,0,0,0);
    input.joystick(1,1,-1);
    input.joystick(1,std::numeric_limits<float>::quiet_NaN(),1);
    expect(0,0,0,0);
    input.joystick(1,1,-1);
    input.joystick(1,-1,1.1f);
    expect(0,0,0,0);

    // The physical stick takes over while the first optical axis is being
    // delivered. The remaining optical axis cannot overwrite the handoff.
    host.reenter=[&] { legacy->UpdateScalarComponent(ly,-.9f,0); };
    input.joystick(0,.3f,.8f);
    expect(0,-.9f,0,0);
    input.disconnect(0);
    std::thread optical([&] {
        for (int i=0;i<200;++i) input.joystick(0,-1,1);
    });
    for (int i=0;i<200;++i) input.select(0,(i&1)!=0);
    optical.join();
    expect(0,0,0,0);
    input.joystick(1,.2f,-.3f);
    input.deactivate(1);
    input.joystick(1,1,-1);
    expect(0,0,0,0);
}

void run() {
    Fake host,old;
    old.next+=0x100000;
    FusionInput input;
    check(!input.activate(0,left,3,indexInputs),"missing API");
    input.configure(&host);
    check(input.activate(0,left,3,indexInputs) && input.activate(1,right,8,indexInputs),"activation");
    check(host.tracking.at(left)==VRSkeletalTracking_Partial && host.tracking.at(right)==VRSkeletalTracking_Partial,
          "Index uses partial tracking on both hands");
    check(!input.legacy(nullptr),"no legacy ABI");
    auto* legacy=input.legacy(&old);
    check(legacy && legacy!=&input,"separate ABIs");

    uint64_t a{},touch{},stick{},force{},haptic{},rightHaptic{},skeleton{};
    check(!input.CreateBooleanComponent(left,"/input/a/click",&a) &&
          !legacy->CreateBooleanComponent(left,"/input/a/touch",&touch) &&
          !input.CreateScalarComponent(right,"/input/thumbstick/x",&stick,
              VRScalarType_Absolute,VRScalarUnits_NormalizedTwoSided) &&
          !input.CreateScalarComponent(left,"/input/grip/force",&force,
              VRScalarType_Absolute,VRScalarUnits_NormalizedOneSided) &&
          !input.CreateHapticComponent(left,"/output/haptic",&haptic) &&
          !input.CreateHapticComponent(right,"/output/haptic",&rightHaptic) &&
          !legacy->CreateSkeletonComponent(left,"/input/skeleton/left","/skeleton/hand/left","/pose/raw",
              VRSkeletalTracking_Partial,nullptr,0,&skeleton),"reuse handles");
    check(host.paths.size()==52 && old.paths.empty(),"no duplicate registration");
    check(host.paths.at({left,"/input/a/click"})==a &&
          host.paths.at({left,"/input/skeleton/left"})==skeleton,"stable handles");

    uint64_t extra{};
    check(!legacy->CreateBooleanComponent(other,"/input/a/click",&extra) &&
          !legacy->UpdateBooleanComponent(extra,true,.01) && old.values[extra]==1.f &&
          old.lastOffset==.01 && !host.values.contains(extra),"other device kept _004");
    VREyeTrackingData_t eye{};
    check(!legacy->UpdateEyeTrackingComponent(42,&eye,0) && old.eyes==&eye && !host.eyes,
          "legacy eye payload must not cross ABI");
    check(input.UpdatePoseComponent(42,nullptr,0)==VRInputError_NoData,"pass through errors");

    VRBoneTransform_t bones[31]{};
    bones[30].position.v[0]=.5f;
    check(input.optical(0,bones) && host.skeletons[{skeleton,0}]==.5f && host.skeletons[{skeleton,1}]==.5f,
          "optical both ranges");
    bones[30].position.v[0]=.25f;
    check(legacy->UpdateSkeletonComponent(skeleton,VRSkeletalMotionRange_WithController,bones,30)
          ==VRInputError_InvalidBoneCount,"reject malformed skeleton");
    for (int i=0;i<2;++i) {
        bones[30].position.v[0]=.25f+i*.5f;
        check(!legacy->UpdateSkeletonComponent(skeleton,EVRSkeletalMotionRange(i),bones,31),"capture physical bones");
    }
    check(host.skeletons[{skeleton,0}]==.5f && old.skeletons.empty(),"physical skeleton suppressed");
    input.onPress(&input,[](void* ctx,int side) {
        auto& source=*static_cast<FusionInput*>(ctx);
        check(source.pressed(side),"press visible inside callback");
        source.select(side,true);
    });
    check(!legacy->UpdateBooleanComponent(touch,true,0) && !input.UpdateScalarComponent(force,.1f,0) &&
          !input.UpdateScalarComponent(stick,-.15f,0) && !input.pressed(0) && !input.pressed(1) &&
          host.history.empty(),"noise and touch do not switch");
    check(!input.UpdateBooleanComponent(a,true,-.01) && !input.UpdateBooleanComponent(a,false,-.003),
          "short press");
    std::vector<float> edges;
    for (const auto& [handle,value]:host.history) if (handle==a) edges.push_back(value);
    check(edges==std::vector<float>({1.f,0.f}) && host.lastOffset==-.003 && !input.pressed(0),"exact edges");
    check(host.values[touch]==1 && host.values[force]==.1f && host.skeletons[{skeleton,0}]==.25f &&
          host.skeletons[{skeleton,1}]==.75f && !input.optical(0,bones),"replay cached values");
    check(!host.values.contains(stick),"other side independent");

    VREvent_t event{};
    event.eventType=VREvent_Input_HapticVibration;
    event.trackedDeviceIndex=3;
    event.data.hapticVibration={left,haptic,.05f,100.f,.25f};
    check(input.allowHaptic(event),"active haptic");
    event.data.hapticVibration={right,rightHaptic,.05f,100.f,.25f};
    check(!input.allowHaptic(event),"inactive haptic");
    event.data.hapticVibration={};
    event.trackedDeviceIndex=8;
    check(!input.allowHaptic(event),"legacy id only");
    event.trackedDeviceIndex=12;
    check(input.allowHaptic(event),"unrelated haptic");
    input.UpdateScalarComponent(stick,-.2f,-.01);
    check(input.pressed(1) && host.values[stick]==-.2f,"negative joystick pickup");
    input.select(0,false);
    check(host.values[touch]==0 && host.values[force]==0 && host.values[stick]==-.2f,"neutral only selected hand");
    input.UpdateScalarComponent(force,.11f,0);
    check(input.pressed(0) && host.values[force]==.11f,"grip pickup");
    input.disconnect(0);
    check(!input.pressed(0) && host.values[force]==0 && host.values[stick]==-.2f,"disconnect neutral");
    bones[30].position.v[0]=1.f;
    input.optical(0,bones);
    input.select(0,true);
    check(!host.values[force] && !host.values[touch] && host.skeletons[{skeleton,0}]==1.f,"no stale replay");

    // A switch that happens while the backend is still in Update must win.
    host.reenter=[&] { input.select(0,false); };
    input.UpdateBooleanComponent(a,true,0);
    check(host.values[a]==0 && input.optical(0,bones),"no residual press on reentrant handoff");
    input.UpdateBooleanComponent(a,false,0);
    std::thread leftUpdates([&] {
        for (int i=0;i<200;++i) {
            input.UpdateBooleanComponent(a,true,0);
            input.UpdateBooleanComponent(a,false,0);
        }
    });
    for (int i=0;i<200;++i) input.select(1,(i&1)!=0);
    leftUpdates.join();
    input.deactivate(1);
    check(!input.pressed(0) && !input.pressed(1) && !host.values[a] && !host.values[stick],"concurrent release");
}
}

int main() try {
    controllerLayouts();
    estimatedSkeleton();
    laserTrigger();
    opticalSticks();
    run();
    std::puts("Controller fusion input tests passed");
    return 0;
} catch (const std::exception& e) {
    std::fprintf(stderr,"Fusion input test failed: %s\n",e.what());
    return 1;
}
