#pragma once

#include "controllers/profile.h"
#include "hand_skeleton.h"

namespace psvrp::lighthouse::fusion {

// A fixed, relaxed grasp around the grip point, for Estimated controllers
// without finger data. It is independent of buttons and the last optical
// frame. No positions from this local model are published as hand tracking.
inline bool estimatedGrip(bool left,const controllers::Grip& grip,pvr::HandBones& bones) {
    using namespace DirectX;
    // Millimetres from the controller grip. "inward" points from the
    // wrist through the handle. The thumb rests above the curled fingers.
    struct Point { float up,inward,back; };
    constexpr Point points[26]{
        {}, {0,-26,60}, // /pose/raw, wrist
        {20,-23,34}, {40,0,17}, {42,24,-2}, {39,36,-17},
        {17,-24,36}, {29,-25,-23}, {29,-1,-55}, {29,23,-49}, {29,33,-32},
        {6,-28,36}, {10,-26,-29}, {10,6,-53}, {10,29,-39}, {10,31,-20},
        {-5,-27,36}, {-9,-26,-24}, {-9,6,-45}, {-9,29,-31}, {-9,31,-13},
        {-15,-24,36}, {-28,-24,-17}, {-28,3,-33}, {-28,23,-23}, {-28,25,-8},
    };
    const float sign=left?1.f:-1.f;
    const auto across=XMVectorSet(0,sign,0,0);
    const auto local=[&](int i) {
        const auto& p=points[i];
        return XMVectorSet(sign*p.inward*.001f,p.up*.001f,p.back*.001f,0);
    };
    psvrp::hands::Hand hand{};
    hand.valid=0x03ffffff;
    hand.joints[0].qw=1; // Keep the controller's raw pose as the skeleton root.
    for (int i=1;i<26;++i) {
        // OpenXR fingers extend along local -Z. Each tip keeps the
        // orientation of the distal joint. The wrist faces forward.
        const int start=i%5==0 ? i-1 : i;
        const auto z=i==1?XMVectorSet(0,0,1,0):
            XMVector3Normalize(XMVectorSubtract(local(start),local(start+1)));
        const auto y=XMVector3Normalize(XMVector3Cross(z,across));
        const auto x=XMVector3Cross(y,z);
        XMFLOAT4 q;
        XMStoreFloat4(&q,XMQuaternionRotationMatrix(XMMATRIX(x,y,z,g_XMIdentityR3)));
        const auto p=local(i);
        hand.joints[i]={float(grip[0])+XMVectorGetX(p),float(grip[1])+XMVectorGetY(p),
                        float(grip[2])+XMVectorGetZ(p),q.x,q.y,q.z,q.w};
    }
    return pvr::handSkeleton(hand,left,bones);
}
} // namespace psvrp::lighthouse::fusion
