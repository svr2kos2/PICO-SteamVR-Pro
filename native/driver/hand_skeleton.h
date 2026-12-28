#pragma once

#include "psvrp_hands.h"
#include <DirectXMath.h>
#include <openvr_driver.h>
#include <cmath>

namespace pvr {
using HandBones = vr::VRBoneTransform_t[31];

// The controller pose is the unmodified palm, in the same tracking space as
// the HMD. OpenVR wants the wrist relative to that root, the fingers relative
// to their parents and the five auxiliary bones relative to the root again.
inline bool handSkeleton(const psvrp::hands::Hand& hand, bool left, HandBones& bones) {
    using namespace DirectX;
    if (hand.valid!=0x03ffffff) return false;
    constexpr float s=.7071067811865475f;
    const auto wrist=XMVectorSet(s,left?s:-s,0,0);
    const auto finger=left?XMVectorSet(s,0,-s,0):XMVectorSet(0,-s,0,s);
    XMVECTOR positions[26],rotations[26];
    for (int i=0;i<26;++i) {
        const auto& j=hand.joints[i];
        const float norm=j.qx*j.qx+j.qy*j.qy+j.qz*j.qz+j.qw*j.qw;
        if (!(norm>.97f && norm<1.03f && std::abs(j.x)<100 && std::abs(j.y)<100 && std::abs(j.z)<100))
            return false;
        positions[i]=XMVectorSet(j.x,j.y,j.z,1);
        const auto q=XMQuaternionNormalize(XMVectorSet(j.qx,j.qy,j.qz,j.qw));
        // OpenXR extends along -Z and curls toward -Y. The OpenVR reference
        // skeleton extends toward +X on the left and -X on the right.
        rotations[i]=i ? XMQuaternionMultiply(i==1?wrist:finger,q) : q;
    }
    auto relative=[&](int parent,int child) -> vr::VRBoneTransform_t {
        const auto inverse=XMQuaternionConjugate(rotations[parent]);
        const auto delta=XMVector3Rotate(XMVectorSubtract(positions[child],positions[parent]),inverse);
        XMFLOAT4 q;
        XMStoreFloat4(&q,XMQuaternionMultiply(rotations[child],inverse));
        return {{{XMVectorGetX(delta),XMVectorGetY(delta),XMVectorGetZ(delta),1}}, {q.w,q.x,q.y,q.z}};
    };
    bones[0]={{{0,0,0,1}},{1,0,0,0}};
    for (int i=1;i<26;++i) {
        const int parent=(i==2 || i==6 || i==11 || i==16 || i==21) ? 1 : i-1;
        bones[i]=relative(parent,i);
    }
    for (int i=0;i<5;++i) bones[26+i]=relative(0,4+i*5);
    return true;
}
} // namespace pvr
