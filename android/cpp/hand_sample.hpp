#pragma once
#include <openxr/openxr.h>
#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>

// Fixed JNI payload, not a network struct. Keep the 26-bit masks out of floats.
struct HandSample {
    static_assert(XR_HAND_JOINT_COUNT_EXT==26 && XR_HAND_JOINT_PALM_EXT==0 &&
                  XR_HAND_JOINT_THUMB_TIP_EXT==5 && XR_HAND_JOINT_INDEX_TIP_EXT==10);
    static constexpr int stride=1+7*XR_HAND_JOINT_COUNT_EXT;
    int32_t mask[2]{};
    std::array<float,2*stride> data{};

    // Build a new sample every frame. Invalid joints never inherit a previous pose.
    void set(int side,const XrHandJointLocationEXT (&joints)[XR_HAND_JOINT_COUNT_EXT],float pinch) {
        auto* hand=data.data()+side*stride;
        constexpr auto both=XR_SPACE_LOCATION_POSITION_VALID_BIT | XR_SPACE_LOCATION_ORIENTATION_VALID_BIT;
        for (int i=0;i<XR_HAND_JOINT_COUNT_EXT;++i) {
            const auto& j=joints[i];
            if ((j.locationFlags&both)!=both) continue;
            const auto& p=j.pose.position;
            const auto& q=j.pose.orientation;
            const auto n=q.x*q.x+q.y*q.y+q.z*q.z+q.w*q.w;
            if (!(n>=.98f && n<=1.02f && std::abs(p.x)<100.f &&
                  std::abs(p.y)<100.f && std::abs(p.z)<100.f)) continue;
            const float k=1.f/std::sqrt(n);
            auto* dest=hand+1+7*i;
            dest[0]=p.x; dest[1]=p.y; dest[2]=p.z;
            dest[3]=k*q.x; dest[4]=k*q.y; dest[5]=k*q.z; dest[6]=k*q.w;
            mask[side]|=1<<i;
        }
        constexpr int thumb=XR_HAND_JOINT_THUMB_TIP_EXT,index=XR_HAND_JOINT_INDEX_TIP_EXT;
        constexpr int tips=(1<<thumb)|(1<<index);
        if ((mask[side]&tips)!=tips) return;
        if (!std::isfinite(pinch)) {
            const auto& a=joints[thumb].pose.position;
            const auto& b=joints[index].pose.position;
            const float x=a.x-b.x,y=a.y-b.y,z=a.z-b.z;
            // No active pinch action. Map 40 mm apart to open and 15 mm to closed.
            pinch=(.040f-std::sqrt(x*x+y*y+z*z))/.025f;
        }
        hand[0]=std::clamp(pinch,0.f,1.f);
    }
};
