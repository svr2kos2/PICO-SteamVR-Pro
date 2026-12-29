#pragma once
#include <openxr/openxr.h>
#include <cmath>
#include <cstdint>

// Filter each UUID independently. A newly discovered room must never inherit
// another anchor's stability window, even if the poses happen to coincide.
struct AnchorTracking {
    enum class State { Pending, Tracked, Missing, Unavailable=4 };
    XrPosef reference{};
    XrTime validSince=0;
    bool visible=false;

    static State aggregate(unsigned count,bool waiting,State previous) {
        // Never truncate the list: that could hide a conflicting calibration.
        if (count>128) return State::Unavailable;
        if (count) return State::Tracked;
        // Creating the first anchor in a ready, empty room does not invalidate
        // its reference space. Keep reporting an empty set while it stabilizes.
        if (waiting && previous!=State::Missing) return State::Pending;
        return State::Missing;
    }

    static bool locate(XrSpace space,XrSpace world,XrTime t,XrPosef& pose) {
        constexpr auto flags=XR_SPACE_LOCATION_POSITION_VALID_BIT | XR_SPACE_LOCATION_ORIENTATION_VALID_BIT |
            XR_SPACE_LOCATION_POSITION_TRACKED_BIT | XR_SPACE_LOCATION_ORIENTATION_TRACKED_BIT;
        XrSpaceLocation loc{};
        loc.type=XR_TYPE_SPACE_LOCATION;
        if (xrLocateSpace(space,world,t,&loc)!=XR_SUCCESS || (loc.locationFlags&flags)!=flags) return false;
        pose=loc.pose;
        const auto& p=pose.position;
        const auto& q=pose.orientation;
        const float norm=q.x*q.x+q.y*q.y+q.z*q.z+q.w*q.w;
        if (!(std::abs(p.x)<=100 && std::abs(p.y)<=100 && std::abs(p.z)<=100 &&
              norm>=.99f && norm<=1.01f)) return false;
        const float k=1.f/std::sqrt(norm);
        pose.orientation={q.x*k,q.y*k,q.z*k,q.w*k};
        return true;
    }
    bool nearReference(const XrPosef& pose) const {
        const auto u=reference.position,v=pose.position;
        const auto p=reference.orientation,q=pose.orientation;
        return std::hypot(u.x-v.x,u.y-v.y,u.z-v.z)<.004f &&
               std::abs(p.x*q.x+p.y*q.y+p.z*q.z+p.w*q.w)>.999998f;
    }
    bool update(XrSpace space,XrSpace world,XrTime t) {
        const bool before=visible;
        XrPosef pose{};
        if (!locate(space,world,t,pose)) {
            validSince=0;
        } else if (!validSince || !nearReference(pose)) {
            reference=pose;
            validSince=t;
        }
        visible=validSince && t-validSince>=250000000LL;
        return before!=visible;
    }
};

// XRA3 identifies the floor-shifted LOCAL frame used by POS1. Losing the
// last visible anchor changes the snapshot, not this coordinate system.
struct AnchorReports {
    using State=AnchorTracking::State;
    State last=State::Pending;
    XrTime next=0;
    int32_t generation=1;

    bool publish(State state,XrTime at) {
        if (state==last && at<next) return false;
        next=at+100000000LL;
        last=state;
        return true;
    }
    // Focus loss or a sync pause only invalidates the visible set. The
    // XR world is fixed after startup. XFL1 updates only the PC translation.
    bool invalidate(const XrEventDataReferenceSpaceChangePending* change=nullptr) {
        if (change) {
            if (change->referenceSpaceType!=XR_REFERENCE_SPACE_TYPE_LOCAL) return false;
            generation=generation==INT32_MAX?1:generation+1;
        }
        last=State::Pending;
        next=0;
        return true;
    }
};
