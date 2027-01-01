#pragma once

#include "controllers/profile.h"
#include "estimated_grip.h"
#include "observation.h"
#include <algorithm>
#include <array>
#include <atomic>
#include <cmath>
#include <mutex>
#include <optional>
#include <string_view>
#include <utility>
#include <vector>

namespace psvrp::lighthouse {
using namespace vr;

namespace fusion {
using Handle=VRInputComponentHandle_t;
using Props=PropertyContainerHandle_t;
using Bones=std::array<VRBoneTransform_t,31>;
using controllers::InputLayout;
using controllers::Kind;
using controllers::Role;

inline constexpr const char* skeletons[]{"/input/skeleton/left","/input/skeleton/right"};

struct Control {
    Handle handle{};
    float value{};
    unsigned clickBit{};
};
// Stable panel labels across learned profiles. Never classify touch or
// arbitrary analog motion as a click. Unknown buttons share the last bit.
inline unsigned clickBit(std::string_view path) {
    if (!path.ends_with("/click")) return 0;
    constexpr std::string_view paths[]={"/input/a/click","/input/b/click","/input/trigger/click",
        "/input/grip/click","/input/thumbstick/click","/input/trackpad/click","/input/system/click",
        "/input/application_menu/click","/input/x/click","/input/y/click"};
    for (unsigned i=0;i<std::size(paths);++i) if (path==paths[i]) return 1u<<i;
    return 1u<<10;
}
// Dashboard clicks use each controller's thresholds without changing the
// application's analog stream.
// A physical click may arrive before or after its analog report.
struct LaserTrigger {
    bool down=false,click=false;
    float pressure=0;
    uint64_t sequence=0;

    void observe(bool button,float value,uint64_t& counter,const InputLayout& layout) {
        if (button) click=value!=0;
        else pressure=value;
        const bool active=click || (down ? pressure>layout.triggerRelease : pressure>=layout.triggerPress);
        if (active && !down) sequence=++counter;
        down=active;
    }
};
struct Hand {
    Props props{};
    uint32_t id=k_unTrackedDeviceIndexInvalid;
    Handle haptic{},skeleton{},stickX{},stickY{};
    InputLayout layout{}; // The selected profile owns its component span and paths.
    std::vector<Control> controls;
    std::optional<Bones> physicalBones[2];
    std::optional<Bones> estimated;
    bool physical=false;
    LaserTrigger trigger;

    bool create(IVRDriverInput* api,int side,const controllers::Grip& grip) {
        if (layout.tracking==VRSkeletalTracking_Estimated) {
            pvr::HandBones bones;
            if (!estimatedGrip(side==0,grip,bones)) return false;
            std::copy_n(bones,31,estimated.emplace().begin());
        }
        controls.resize(layout.components.size());
        for (size_t i=0;i<controls.size();++i) {
            const auto& c=layout.components[i];
            controls[i].clickBit=c.kind==Kind::Button ? clickBit(c.path) : 0;
            auto& h=controls[i].handle;
            const auto units=c.kind==Kind::Axis?VRScalarUnits_NormalizedTwoSided:VRScalarUnits_NormalizedOneSided;
            const auto error=c.kind==Kind::Button?api->CreateBooleanComponent(props,c.path,&h):
                api->CreateScalarComponent(props,c.path,&h,VRScalarType_Absolute,units);
            if (error || !h) return false;
            if (c.role==Role::StickX) stickX=h;
            if (c.role==Role::StickY) stickY=h;
        }
        if (layout.haptic && (api->CreateHapticComponent(props,layout.haptic,&haptic) || !haptic)) return false;
        return !api->CreateSkeletonComponent(props,skeletons[side],side?"/skeleton/hand/right":"/skeleton/hand/left",
                   "/pose/raw",layout.tracking,nullptr,0,&skeleton) && skeleton;
    }
    bool pressed() const {
        for (size_t i=0;i<controls.size();++i)
            if (std::abs(controls[i].value)>layout.components[i].threshold) return true;
        return false;
    }
};

struct Report {
    Kind kind;
    Handle handle;
    float value{};
    double offset{};
    EVRSkeletalMotionRange range{};
    Bones bones{};

    EVRInputError send(IVRDriverInput* api) const {
        if (kind==Kind::Skeleton) return api->UpdateSkeletonComponent(handle,range,bones.data(),31);
        if (kind==Kind::Button) return api->UpdateBooleanComponent(handle,value!=0,offset);
        return api->UpdateScalarComponent(handle,value,offset);
    }
};

class Channels {
    mutable std::mutex lock;
    IVRDriverInput* real=nullptr;
    ControllerObservation* observation=nullptr;
    Hand hands[2];
    uint64_t triggerSequence=0;
    void* context=nullptr;
    void (*pickup)(void*,int)=nullptr;

    // State change and output ordering are atomic. The active writer drains
    // concurrent and reentrant requests too, without calling SteamVR or
    // the source selector under the lock. A press and release are two edges.
    std::vector<Report> pending;
    bool writing=false;
    EVRInputError flush(std::unique_lock<std::mutex>& guard) {
        if (writing || pending.empty()) return VRInputError_None;
        writing=true;
        auto result=VRInputError_None;
        for (size_t i=0;i<pending.size();++i) {
            const auto report=pending[i];
            guard.unlock();
            const auto error=report.send(real);
            guard.lock();
            if (!result) result=error;
        }
        pending.clear();
        writing=false;
        return result;
    }
    void switchTo(Hand& hand,bool physical) {
        if (!hand.props || hand.physical==physical) return;
        hand.physical=physical;
        for (size_t i=0;i<hand.controls.size();++i) {
            const auto& c=hand.controls[i];
            pending.emplace_back(hand.layout.components[i].kind,c.handle,physical?c.value:0.f);
        }
        if (physical) {
            for (int r=0;r<2;++r) {
                const auto& bones=hand.physicalBones[r]?hand.physicalBones[r]:hand.estimated;
                if (bones) pending.push_back({Kind::Skeleton,hand.skeleton,0,0,EVRSkeletalMotionRange(r),*bones});
            }
        }
    }
    // Write only the emitted vector. controls[] remains the physical
    // driver's cache for pickup, replay and the next real axis update.
    // VRChat binds position to move/rotate and touch to a separate gesture.
    void stick(const Hand& hand,float x,float y) {
        if (!hand.props || hand.physical || !hand.stickX || !hand.stickY) return;
        if (!(std::abs(x)<=1.f && std::abs(y)<=1.f)) x=y=0.f;
        pending.emplace_back(Kind::Axis,hand.stickX,x);
        pending.emplace_back(Kind::Axis,hand.stickY,y);
    }
public:
    void configure(IVRDriverInput* api,ControllerObservation* learner) { real=api; observation=learner; }
    void onPress(void* ctx,void (*fn)(void*,int)) {
        std::lock_guard guard(lock);
        context=ctx;
        pickup=fn;
    }
    bool activate(int side,Props props,uint32_t id,const InputLayout& layout,const controllers::Grip& grip) {
        if (!props || !real || side<0 || side>=2 || !layout.valid()) return false;
        Hand hand;
        hand.props=props;
        hand.id=id;
        hand.layout=layout;
        if (!hand.create(real,side,grip)) return false;
        std::lock_guard guard(lock);
        // Reserve both hands' controls and both motion ranges, including
        // space for a second handoff from a reentrant SteamVR callback.
        pending.reserve(2*(hand.controls.size()+hands[1-side].controls.size()+4));
        hands[side]=std::move(hand);
        return true;
    }
    void reset(int side,bool deactivate) {
        std::unique_lock guard(lock);
        auto& hand=hands[side];
        // Repeated disconnected physical poses must not cancel a live optical
        // stick. Deactivation, in contrast, releases either source.
        if (hand.physical) switchTo(hand,false);
        else if (deactivate) stick(hand,0,0);
        if (deactivate) hand={};
        else {
            hand.trigger={};
            for (auto& c:hand.controls) c.value=0;
            for (auto& bones:hand.physicalBones) bones.reset();
        }
        flush(guard);
    }
    void select(int side,bool physical) {
        std::unique_lock guard(lock);
        switchTo(hands[side],physical);
        flush(guard);
    }
    void joystick(int side,float x,float y) {
        std::unique_lock guard(lock);
        stick(hands[side],x,y);
        flush(guard);
    }
    bool pressed(int side) const {
        std::lock_guard guard(lock);
        return hands[side].pressed();
    }
    unsigned buttonState() const {
        std::lock_guard guard(lock);
        unsigned result=0;
        for (int side=0;side<2;++side) {
            const auto& hand=hands[side];
            if (!hand.physical || !hand.props) continue;
            unsigned bits=0x8000u;
            for (const auto& control:hand.controls)
                if (control.value!=0) bits|=control.clickBit;
            result|=bits<<(16*side);
        }
        return result;
    }
    LaserTrigger trigger(int side) const {
        std::lock_guard guard(lock);
        return hands[side].trigger;
    }
    bool optical(int side,const VRBoneTransform_t* bones) {
        std::unique_lock guard(lock);
        const auto& hand=hands[side];
        if (!hand.props || hand.physical || !bones) return false;
        for (int r=0;r<2;++r) {
            auto& report=pending.emplace_back(Kind::Skeleton,hand.skeleton,0.f,0.,EVRSkeletalMotionRange(r));
            std::copy_n(bones,31,report.bones.begin());
        }
        return !flush(guard);
    }
    bool allowHaptic(const VREvent_t& event) const {
        if (event.eventType!=VREvent_Input_HapticVibration) return true;
        const auto& h=event.data.hapticVibration;
        std::lock_guard guard(lock);
        for (const auto& hand:hands) {
            if (!hand.props) continue;
            if (h.componentHandle && hand.haptic==h.componentHandle) return hand.physical;
            if (!h.componentHandle && hand.id!=k_unTrackedDeviceIndexInvalid && event.trackedDeviceIndex==hand.id)
                return hand.haptic && hand.physical && (!h.containerHandle || hand.props==h.containerHandle);
            if (!h.componentHandle && h.containerHandle==hand.props) return hand.haptic && hand.physical;
        }
        return true;
    }

    // Both ABI frontends share exactly the handles initially created via
    // _005. Return nullopt only for components owned by the original driver.
    std::optional<EVRInputError> reuse(Props props,const char* name,Handle* out,Kind kind,int level=0) const {
        if (!props) return {};
        if (observation) observation->component(props,kind,name,level);
        std::lock_guard guard(lock);
        for (int side=0;side<2;++side) {
            const auto& hand=hands[side];
            if (hand.props!=props) continue;
            if (!name || !*name || !out) return VRInputError_InvalidParam;
            const std::string_view path=name;
            const auto match=[&](Kind expected,Handle handle) {
                if (kind!=expected) return VRInputError_WrongType;
                *out=handle;
                return VRInputError_None;
            };
            if (path==skeletons[side]) return match(Kind::Skeleton,hand.skeleton);
            if (hand.layout.haptic && path==hand.layout.haptic) return match(Kind::Haptic,hand.haptic);
            for (size_t i=0;i<hand.controls.size();++i) {
                const auto& spec=hand.layout.components[i];
                if (path==spec.path) return match(spec.kind,hand.controls[i].handle);
            }
            return {};
        }
        return {};
    }
    std::optional<EVRInputError> update(Handle h,bool button,float value,double offset) {
        if (!h) return {};
        std::unique_lock guard(lock);
        for (int side=0;side<2;++side) {
            auto& hand=hands[side];
            if (!hand.props) continue;
            for (size_t i=0;i<hand.controls.size();++i) {
                auto& c=hand.controls[i];
                if (h!=c.handle) continue;
                const auto& spec=hand.layout.components[i];
                if (button!=(spec.kind==Kind::Button)) return VRInputError_WrongType;
                if (!std::isfinite(value)) return VRInputError_InvalidParam;
                c.value=value;
                if (spec.role==Role::Trigger) hand.trigger.observe(button,value,triggerSequence,hand.layout);
                if (hand.physical) {
                    pending.push_back({spec.kind,h,value,offset});
                    return flush(guard);
                }
                if (pickup && std::abs(value)>spec.threshold) {
                    auto fn=pickup;
                    auto* ctx=context;
                    guard.unlock();
                    fn(ctx,side); // select(true) replays this edge before the backend can release it.
                }
                return VRInputError_None;
            }
        }
        return {};
    }
    std::optional<EVRInputError> skeleton(Handle h,EVRSkeletalMotionRange range,
                                         const VRBoneTransform_t* bones,uint32_t count) {
        if (!h) return {};
        std::unique_lock guard(lock);
        for (auto& hand:hands) if (h==hand.skeleton) {
            if (count!=31) return VRInputError_InvalidBoneCount;
            if (!bones || (range!=VRSkeletalMotionRange_WithController && range!=VRSkeletalMotionRange_WithoutController))
                return VRInputError_InvalidParam;
            auto& saved=hand.physicalBones[range].emplace();
            std::copy_n(bones,31,saved.begin());
            if (!hand.physical) return VRInputError_None;
            pending.push_back({Kind::Skeleton,h,0,0,range,saved});
            return flush(guard);
        }
        return {};
    }
};

// _004 and _005 have the same method slots on Windows x64. The eye payload
// grew in _005: never read it here or pass it to a different ABI. Unrelated
// devices keep the exact interface with which they registered each handle.
class Port : public IVRDriverInput {
    Channels& channels;
    std::atomic<IVRDriverInput*> target{};
    IVRDriverInput* api() const { return target.load(std::memory_order_acquire); }
public:
    explicit Port(Channels& shared):channels(shared) {}
    void bind(IVRDriverInput* input) { target.store(input,std::memory_order_release); }
    EVRInputError CreateBooleanComponent(Props p,const char* name,Handle* out) override {
        if (auto r=channels.reuse(p,name,out,Kind::Button)) return *r;
        return api()->CreateBooleanComponent(p,name,out);
    }
    EVRInputError UpdateBooleanComponent(Handle h,bool value,double offset) override {
        if (auto r=channels.update(h,true,float(value),offset)) return *r;
        return api()->UpdateBooleanComponent(h,value,offset);
    }
    EVRInputError CreateScalarComponent(Props p,const char* name,Handle* out,EVRScalarType type,EVRScalarUnits units) override {
        if (auto r=channels.reuse(p,name,out,units==VRScalarUnits_NormalizedTwoSided?Kind::Axis:Kind::Scalar)) return *r;
        return api()->CreateScalarComponent(p,name,out,type,units);
    }
    EVRInputError UpdateScalarComponent(Handle h,float value,double offset) override {
        if (auto r=channels.update(h,false,value,offset)) return *r;
        return api()->UpdateScalarComponent(h,value,offset);
    }
    EVRInputError CreateHapticComponent(Props p,const char* name,Handle* out) override {
        if (auto r=channels.reuse(p,name,out,Kind::Haptic)) return *r;
        return api()->CreateHapticComponent(p,name,out);
    }
    EVRInputError CreateSkeletonComponent(Props p,const char* name,const char* path,const char* base,
            EVRSkeletalTrackingLevel level,const VRBoneTransform_t* limits,uint32_t count,Handle* out) override {
        if (auto r=channels.reuse(p,name,out,Kind::Skeleton,int(level))) return *r;
        return api()->CreateSkeletonComponent(p,name,path,base,level,limits,count,out);
    }
    EVRInputError UpdateSkeletonComponent(Handle h,EVRSkeletalMotionRange range,const VRBoneTransform_t* bones,uint32_t count) override {
        if (auto r=channels.skeleton(h,range,bones,count)) return *r;
        return api()->UpdateSkeletonComponent(h,range,bones,count);
    }
    EVRInputError CreatePoseComponent(Props p,const char* name,Handle* out) override {
        return api()->CreatePoseComponent(p,name,out);
    }
    EVRInputError UpdatePoseComponent(Handle h,const HmdMatrix34_t* pose,double offset) override {
        return api()->UpdatePoseComponent(h,pose,offset);
    }
    EVRInputError CreateEyeTrackingComponent(Props p,const char* name,Handle* out) override {
        return api()->CreateEyeTrackingComponent(p,name,out);
    }
    EVRInputError UpdateEyeTrackingComponent(Handle h,const VREyeTrackingData_t* eyes,double offset) override {
        return api()->UpdateEyeTrackingComponent(h,eyes,offset);
    }
};
} // namespace fusion

class FusionInput final : public fusion::Port {
    fusion::Channels state;
    fusion::Port older{state};
public:
    FusionInput():Port(state) {}
    void configure(IVRDriverInput* real,ControllerObservation* learner=nullptr) {
        bind(real);
        state.configure(real,learner);
    }
    IVRDriverInput* legacy(void* original004) {
        if (!original004) return nullptr;
        older.bind(static_cast<IVRDriverInput*>(original004));
        return &older;
    }
    void onPress(void* ctx,void (*fn)(void*,int)) { state.onPress(ctx,fn); }
    bool activate(int side,PropertyContainerHandle_t props,uint32_t id,const controllers::InputLayout& layout,
                  const controllers::Grip& grip={}) {
        return state.activate(side,props,id,layout,grip);
    }
    void deactivate(int side) { state.reset(side,true); }
    void disconnect(int side) { state.reset(side,false); }
    void select(int side,bool physical) { state.select(side,physical); }
    void joystick(int side,float x,float y) { state.joystick(side,x,y); }
    bool pressed(int side) const { return state.pressed(side); }
    unsigned buttonState() const { return state.buttonState(); }
    struct Trigger { bool down{}; uint64_t sequence{}; };
    Trigger trigger(int side) const {
        const auto t=state.trigger(side);
        return {t.down,t.sequence};
    }
    bool optical(int side,const VRBoneTransform_t* bones) { return state.optical(side,bones); }
    bool allowHaptic(const VREvent_t& event) const { return state.allowHaptic(event); }
};
} // namespace psvrp::lighthouse
