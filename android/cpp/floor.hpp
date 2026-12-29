#pragma once
#include "floor_check.hpp"
#include <openxr/openxr.h>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <limits>

// The XR world stays fixed for the entire connection, including in-flight
// frames and passthrough layers. Only the height of the real floor in this
// world is sampled. A positive shift lifts all tracking on the PC.
class Floor {
public:
    struct Height {
        float y=std::numeric_limits<float>::quiet_NaN();
        XrSpaceLocationFlags flags{};
        bool valid() const { return std::isfinite(y); }
    };
    struct Diagnostic {
        XrTime time{};
        Height localFloor,stage,head;
        float initialY{};
        int generation{},source{};
        float shift{};
    };
    using Observer=void (*)(const Diagnostic&);

private:
    static constexpr XrTime ms=1000000;
    static constexpr float threshold=.003f;
    XrSpace local{},stage{},original{},head{};
    Observer observer{};
    Diagnostic last{};
    bool logNext=true;
    XrSession owner{};
    XrTime next{},settle{},missing{},since{},retry{};
    int candidate{},selected{};
    float base{},applied{};
    bool unavailable=false,canLocal=false;
    FloorCheck check;
    float referenceY=std::numeric_limits<float>::quiet_NaN();
    int planeSource=1;

    static Height locate(XrSpace source,XrSpace world,XrTime t,bool ground=true) {
        Height result;
        XrSpaceLocation sample{};
        sample.type=XR_TYPE_SPACE_LOCATION;
        constexpr auto valid=XR_SPACE_LOCATION_POSITION_VALID_BIT|XR_SPACE_LOCATION_ORIENTATION_VALID_BIT;
        if (!source || xrLocateSpace(source,world,t,&sample)!=XR_SUCCESS) return result;
        result.flags=sample.locationFlags;
        if ((result.flags&valid)!=valid || !(std::abs(sample.pose.position.y)<=100.f)) return result;
        const auto q=sample.pose.orientation;
        const float norm=q.x*q.x+q.y*q.y+q.z*q.z+q.w*q.w;
        if (norm>=.99f && norm<=1.01f && (!ground || q.x*q.x+q.z*q.z<.0004f))
            result.y=sample.pose.position.y;
        return result;
    }

    int measure(XrSpace world,XrTime t,float& y) const {
        y=locate(local,world,t).y;
        if (std::isfinite(y)) return 1;
        y=locate(stage,world,t).y;
        return std::isfinite(y)?2:0;
    }

    // Compare both references against the unshifted LOCAL, even when
    // LOCAL_FLOOR is valid and only the unused STAGE has changed. This runs
    // on the existing floor timer, never on the per-frame pose path.
    void diagnose(XrSpace world,XrTime t,bool force) {
        if (!observer || (!force && last.time==t)) return;
        const XrSpace raw=original?original:world;
        const auto a=locate(local,raw,t),b=locate(stage,raw,t);
        auto differs=[](Height x,Height y) {
            return x.valid()!=y.valid() || (x.valid() && std::abs(x.y-y.y)>=threshold);
        };
        if (!force && !logNext && !differs(a,last.localFloor) && !differs(b,last.stage)) return;
        logNext=false;
        last={t,a,b,locate(head,raw,t,false),last.initialY,current.generation,current.source,current.shift};
        observer(last);
    }
public:
    struct Sample {
        int generation=1;
        int source=0;
        float shift=0;
    } current;
    void observe(XrSpace view,Observer sink) { head=view; observer=sink; }
    void init(XrSession session,bool supported) {
        owner=session;
        canLocal=supported;
        XrReferenceSpaceCreateInfo info{};
        info.type=XR_TYPE_REFERENCE_SPACE_CREATE_INFO;
        info.poseInReferenceSpace.orientation.w=1;
        info.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_LOCAL_FLOOR_EXT;
        if (!local && supported && xrCreateReferenceSpace(session,&info,&local)!=XR_SUCCESS) local={};
        info.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_STAGE;
        if (!stage && xrCreateReferenceSpace(session,&info,&stage)!=XR_SUCCESS) stage={};
    }
    void close() {
        if (local) xrDestroySpace(local);
        if (stage) xrDestroySpace(stage);
        if (original) xrDestroySpace(original);
        local=stage=original=XR_NULL_HANDLE;
    }
    // The initial offset keeps legacy hosts and the first POS1 unchanged.
    // Do this before creating any layers referring to the shifted world.
    bool initial(XrSession session,XrSpace& world,XrTime t) {
        float y{};
        const auto source=measure(world,t,y);
        XrReferenceSpaceCreateInfo info{};
        info.type=XR_TYPE_REFERENCE_SPACE_CREATE_INFO;
        info.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_LOCAL;
        info.poseInReferenceSpace.orientation.w=1;
        info.poseInReferenceSpace.position.y=source?y:0;
        XrSpace shifted{};
        if (!source || xrCreateReferenceSpace(session,&info,&shifted)!=XR_SUCCESS) {
            diagnose(world,t,true);
            return false;
        }
        original=world;
        last.initialY=y;
        world=shifted;
        current.source=selected=source;
        diagnose(world,t,true);
        return true;
    }
    void refresh() { next=since=missing=0; logNext=true; check.resume(); }
    bool wantsPlanes(XrTime t) const {
        return t>=settle && check.pending(t);
    }
    void beginPlanes(XrTime t) { check.begin(t); }
    void pausePlanes() { check.pause(); }
    void discardPlanes() {
        check.reset();
        next=since=0;
    }
    // On B3110 the BD location component has returned the unshifted height
    // even when given a LOCAL with a Y offset. Request plain LOCAL explicitly
    // and convert once here instead of relying on that implementation detail.
    XrSpace planeSpace(XrSpace world) const { return original?original:world; }
    struct Comparison { float local,plane,reference,effective; };
    template<class Planes>
    std::optional<Comparison> planes(const Planes& samples,XrTime t) {
        if (!wantsPlanes(t)) return {};
        const auto y=check.sample(samples,t);
        const auto plane=check.worldY(last.initialY);
        if (!y || !plane) return {};
        // Keep the XFL1 reference family stable. A plane located in raw
        // LOCAL also works without either runtime-provided floor space.
        planeSource=selected==2?2:1;
        next=since=0;
        return Comparison{*y,*plane,referenceY,*plane};
    }
    bool changed(const XrEventDataReferenceSpaceChangePending& event) {
        const auto type=event.referenceSpaceType;
        if (type!=XR_REFERENCE_SPACE_TYPE_STAGE && type!=XR_REFERENCE_SPACE_TYPE_LOCAL_FLOOR_EXT &&
            type!=XR_REFERENCE_SPACE_TYPE_LOCAL) return false;
        refresh();
        settle=std::max<XrTime>(settle,event.changeTime+100*ms);
        if (type!=XR_REFERENCE_SPACE_TYPE_LOCAL) return false;
        discardPlanes();
        referenceY=std::numeric_limits<float>::quiet_NaN();
        current.generation=current.generation==INT32_MAX?1:current.generation+1;
        return true;
    }
    bool poll(XrSpace world,XrTime t) {
        if (t<settle || t<next) return false;
        if ((!stage || (canLocal && !local)) && t>=retry) {
            retry=t+3000*ms;
            init(owner,canLocal);
        }
        // The plane has already passed the multi-sample stability test.
        // Never gate it on the availability, accuracy or jitter of a fallback.
        const auto plane=check.worldY(last.initialY);
        const int source=plane?planeSource:measure(world,t,referenceY);
        const bool update=apply(source,plane.value_or(referenceY),t,plane.has_value());
        diagnose(world,t,update);
        return update;
    }
private:
    bool apply(int source,float y,XrTime t,bool plane) {
        next=t+100*ms;
        if (!source) {
            since=0;
            if (!missing) missing=t;
            if (unavailable || t-missing<2500*ms) return false;
            unavailable=true;
            current.source=0;
            return true; // Hold the last valid correction until recovery.
        }
        missing=0;
        if (!unavailable && selected==source && (plane ? y==applied : std::abs(y-applied)<threshold)) {
            since=0;
            next=t+1000*ms;
            return false;
        }
        if (!since || source!=candidate || std::abs(y-base)>.002f) {
            candidate=source;
            base=y;
            since=t;
            return false;
        }
        // A brief LOCAL_FLOOR dropout must not switch a working setup to
        // an inconsistent STAGE. Require a longer stable fallback interval.
        if (t-since<(selected==1 && source==2?1500:200)*ms) return false;
        since=0;
        next=t+1000*ms;
        if (plane || std::abs(y-applied)>=threshold) applied=y;
        unavailable=false;
        current.source=selected=source;
        current.shift=-applied;
        return true;
    }
};
