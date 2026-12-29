#pragma once

#include "psvrp_hands.h"
#include "psvrp_routes.h"
#include <cmath>

namespace psvrp {

// The selected controller owns capture. This ray stays in head coordinates
// until the driver has the matching raw palm for its SteamVR pose offset.
struct DashboardInput {
    float x=0, y=0, z=-1;
    bool click=false, claim=false, locked=false, valid=false;
};

class Dashboard {
    struct Vec {
        float x,y,z;
        Vec operator+(Vec b) const { return {x+b.x,y+b.y,z+b.z}; }
        Vec operator-(Vec b) const { return {x-b.x,y-b.y,z-b.z}; }
        Vec operator*(float n) const { return {x*n,y*n,z*n}; }
        float dot(Vec b) const { return x*b.x+y*b.y+z*b.z; }
        Vec cross(Vec b) const { return {y*b.z-z*b.y,z*b.x-x*b.z,x*b.y-y*b.x}; }
        float length() const { return std::sqrt(dot(*this)); }
    };
    static Vec point(const hands::Hand& h, int i) {
        auto& j=h.joints[i];
        return {j.x,j.y,j.z};
    }
    static Vec rotate(const float* q, Vec v, bool inverse=false) {
        Vec axis{q[0],q[1],q[2]};
        auto t=axis.cross(v)*2;
        return v + t*(inverse ? -q[3] : q[3]) + axis.cross(t);
    }
    static Vec heading(const hands::Snapshot& s) {
        auto back=rotate(s.rotation,{0,0,1});
        back.y=0;
        float n=back.length();
        return n>.1f ? back*(1/n) : Vec{0,0,1};
    }
    Vec aim{0,0,-1}, origin{}, right{}, initial{}, smooth{};
    uint32_t captured=0;
    bool armed=false, moving=false, aiming=false;
    // ShowDashboard can race device activation. Until the first event let
    // SteamVR's lasermouse action set select the active overlay itself.
    bool visible=true, awaitingEvent=true;
    unsigned attempts=0;
    uint64_t holdUntil=0, claimUntil=0, reclaim=0, lastNs=0, lastAt=0;
    void resetPointer(bool keepAim=false) {
        armed=moving=aiming=false;
        captured=0;
        holdUntil=claimUntil=reclaim=0;
        attempts=0;
        if (!keepAim) aim={0,0,-1};
    }
    void claim(uint64_t now) {
        if (!aiming || (reclaim && now>=reclaim)) {
            claimUntil=now+75;
            // Startup can take several seconds before the compositor binds
            // its laser. Retry only during the initial, unconfirmed interval.
            ++attempts;
            reclaim=!aiming ? now+350 : (awaitingEvent && attempts<12 ? now+800 : 0);
            aiming=true;
        }
    }
    // Press and scroll own a target in tracking space. Apply the inverse
    // current head pose while captured, independent of later eye motion.
    bool pointAt(const hands::Snapshot& s,Vec target) {
        Vec head{s.position[0],s.position[1],s.position[2]};
        auto local=rotate(s.rotation,target-head,true);
        float length=local.length();
        if (!(length>=.05f && local.z<-.2f*length)) return false;
        aim=local*(1/length);
        return true;
    }
    void pointer(const hands::Snapshot& s, uint64_t now, uint32_t request,int side) {
        const auto& h=s.hands[side];
        if (captured && !(request&captured)) {
            // Release at the captured target, before following gaze again.
            captured=0;
            holdUntil=now+60;
        }
        if (!captured) {
            Vec eye{s.gaze_in_head[0],s.gaze_in_head[1],s.gaze_in_head[2]};
            claim(now);
            if (now>=holdUntil) aim=eye;
            if (!request) { armed=true; return; }
            // Never click on menu entry or reacquisition while already held.
            // A second gesture cannot steal capture or take over on release.
            const bool accept=armed && now>=holdUntil;
            armed=false;
            if (!accept || (request!=routes::Index && request!=routes::Lock)) return;
            captured=request;
            moving=false;
            initial=smooth=(point(h,5)+point(h,10))*.5f;
            right=Vec{0,1,0}.cross(heading(s));
            Vec head{s.position[0],s.position[1],s.position[2]};
            origin=head+rotate(s.rotation,aim)*1.5f;
        }
        if (captured==routes::Lock) {
            if (!pointAt(s,origin)) resetPointer(true);
            return;
        }
        // The core recognizes the pinch. The driver only needs the fingertip
        // midpoint to drag the target in the user's original view plane.
        constexpr auto tips=(1u<<5)|(1u<<10);
        auto mid=(point(h,5)+point(h,10))*.5f;
        if ((h.valid&tips)!=tips || !((mid-smooth).length()<=.12f)) { resetPointer(true); return; }
        smooth=smooth+(mid-smooth)*.55f;
        Vec delta=smooth-initial;
        auto planar=right*delta.dot(right)+Vec{0,delta.y,0};
        if (planar.length()>.004f && (h.strength==0 || h.strength>.75f)) moving=true;
        if (!pointAt(s,moving ? origin+planar*5.25f : origin)) resetPointer(true);
    }
public:
    static bool usable(const hands::Snapshot& s,int side) {
        constexpr auto required=hands::head_valid|hands::gaze_valid;
        if ((s.flags&required)!=required || !(s.hands[side].valid&1) || !s.sample_ns) return false;
        for (float x:s.position) if (!(std::abs(x)<=1000.f)) return false;
        float norm=0;
        for (float x:s.rotation) norm+=x*x;
        Vec eye{s.gaze_in_head[0],s.gaze_in_head[1],s.gaze_in_head[2]};
        return norm>.97f && norm<1.03f && eye.z<-.2f && eye.length()>.9f && eye.length()<1.1f;
    }
    bool clicking() const { return captured==routes::Index; }
    void visibilityChanged(bool shown) {
        // An explicit activation starts a new capture interval even if the
        // initial optimistic claim happened before SteamVR enabled the laser.
        *this={};
        awaitingEvent=false;
        visible=shown;
    }
    DashboardInput update(const hands::Snapshot* frame,uint64_t nowMs,uint32_t request,int side=1,bool handoff=false) {
        // Check freshness even on repeated samples: the gaze can expire
        // before the hand frame. Cancel capture before accepting new inputs.
        if (!frame || !visible || !usable(*frame,side)) {
            resetPointer(visible);
            lastNs=lastAt=0;
            return {aim.x,aim.y,aim.z};
        }
        if (!lastNs || frame->sample_ns-lastNs>95'000'000 || nowMs-lastAt>95) {
            resetPointer(true);
        }
        if (frame->sample_ns!=lastNs) {
            if (handoff && request) armed=true;
            pointer(*frame,nowMs,request,side);
            lastAt=nowMs;
            lastNs=frame->sample_ns;
        } else if (captured && !(request&captured)) {
            resetPointer(true);
        }
        return {aim.x,aim.y,aim.z,captured==routes::Index,nowMs<claimUntil,captured==routes::Lock,aiming};
    }
};
} // namespace psvrp
