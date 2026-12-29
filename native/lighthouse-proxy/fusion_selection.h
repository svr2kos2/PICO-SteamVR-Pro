#pragma once

#include "alignment.h"
#include "controllers/profile.h"
#include "psvrp_hands.h"
#include <openvr_driver.h>
#include <optional>

namespace psvrp::lighthouse {

// One instance per persistent controller. Both poses are in PICO tracking
// space. The proxy has applied its room correction only to the physical pose.
class FusionSelection {
    bool usingPhysical=false,gripped=false;
    std::optional<uint64_t> pickupSince,releaseSince;
    enum class Gap { Near, Loose, Far };

    static bool tracked(const vr::DriverPose_t& pose) {
        return pose.deviceIsConnected && pose.poseIsValid && pose.result==vr::TrackingResult_Running_OK;
    }

    static Gap gripGap(const controllers::Grip& grip,const vr::DriverPose_t& physical,const vr::DriverPose_t& optical) {
        if (!tracked(physical)) return Gap::Far;
        using namespace psvrp::alignment;
        const auto part=[](const double* t,const vr::HmdQuaternion_t& q) {
            const double pose[]{t[0],t[1],t[2],q.w,q.x,q.y,q.z};
            return fromPose(pose);
        };
        Matrix m;
        try {
            m=compose(part(physical.vecWorldFromDriverTranslation,physical.qWorldFromDriverRotation),
                compose(part(physical.vecPosition,physical.qRotation),
                        part(physical.vecDriverFromHeadTranslation,physical.qDriverFromHeadRotation)));
        } catch (const std::runtime_error&) { return Gap::Far; }
        // Rotate the local grip offset with the full physical transform.
        double distance2=0;
        for (int i=0;i<3;++i) {
            const auto& r=m[i];
            const double delta=r[3]+r[0]*grip[0]+r[1]*grip[1]+r[2]*grip[2]-optical.vecPosition[i];
            distance2+=delta*delta;
        }
        if (distance2<=.10*.10) return Gap::Near;
        if (distance2<=.15*.15) return Gap::Loose;
        return Gap::Far;
    }

public:
    // The caller validates all joints with handSkeleton before submitting
    // the hand. Keep the unmodified palm as the root for the same 31 bones.
    static vr::DriverPose_t palm(const psvrp::hands::Hand* hand) {
        vr::DriverPose_t pose{};
        pose.qWorldFromDriverRotation.w=pose.qDriverFromHeadRotation.w=pose.qRotation.w=1;
        pose.deviceIsConnected=true;
        pose.result=vr::TrackingResult_Running_OutOfRange;
        if (!hand || hand->valid!=0x03ffffff) return pose;
        const auto& p=hand->joints[0];
        const double norm=p.qw*p.qw+p.qx*p.qx+p.qy*p.qy+p.qz*p.qz;
        if (!(norm>.97 && norm<1.03 && std::abs(p.x)<100 && std::abs(p.y)<100 && std::abs(p.z)<100))
            return pose;
        const double scale=1/std::sqrt(norm);
        pose.qRotation={p.qw*scale,p.qx*scale,p.qy*scale,p.qz*scale};
        pose.vecPosition[0]=p.x;
        pose.vecPosition[1]=p.y;
        pose.vecPosition[2]=p.z;
        pose.poseIsValid=true;
        pose.result=vr::TrackingResult_Running_OK;
        return pose;
    }

    // A connected controller can supply the fallback pose without being in
    // the user's hand. Only a press or a sustained grip establishes this.
    bool held() const { return gripped; }
    bool separating() const { return releaseSince.has_value(); }

    bool update(const controllers::Grip& grip,const vr::DriverPose_t& physical,const vr::DriverPose_t& optical,
                bool pressed,uint64_t nowMs,bool pinchEdge=false) {
        // Loss of both poses still leaves the connected controller in charge of
        // buttons. The selected pose stays invalid until tracking returns.
        if (!physical.deviceIsConnected || pressed || !tracked(optical)) {
            pickupSince.reset();
            releaseSince.reset();
            usingPhysical=physical.deviceIsConnected;
            gripped=usingPhysical && (pressed || gripped);
            return usingPhysical;
        }
        // After optical loss the pose may already be physical. Keep measuring
        // pickup independently; the looser release radius cannot prove it.
        const auto gap=gripGap(grip,physical,optical);
        const auto elapsed=[nowMs](std::optional<uint64_t>& since,bool active,uint64_t delay) {
            if (!active) since.reset();
            else if (!since || nowMs<*since) since=nowMs;
            else if (nowMs-*since>=delay) return true;
            return false;
        };
        if (elapsed(pickupSince,!gripped && gap==Gap::Near,45)) usingPhysical=gripped=true;
        // A new pinch after observing an open palm away from a tracked
        // controller need not wait out the rest of the release debounce.
        const bool intentional=pinchEdge && tracked(physical) && separating() && gap==Gap::Far;
        if (elapsed(releaseSince,usingPhysical && gap==Gap::Far,100) || intentional) {
            usingPhysical=gripped=false;
            releaseSince.reset();
        }
        return usingPhysical;
    }
};
} // namespace psvrp::lighthouse
