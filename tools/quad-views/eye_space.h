#pragma once
#include "frames.h"
#include <openxr/openxr.h>
#include <DirectXMath.h>
#include <optional>
#include <unordered_map>

namespace psvrp_quad {
// Use a real VIEW handle for lifetime, offset validation and tracking in
// arbitrary runtime spaces. Only the gaze rotation is supplied by PSVRP.
class EyeSpaces {
    struct Entry { XrSession session; XrPosef offset; };
    std::unordered_map<XrSpace,Entry> spaces;

    struct Transform {
        DirectX::XMVECTOR q,p;
        explicit Transform(const XrPosef& t)
            : q(DirectX::XMVectorSet(t.orientation.x,t.orientation.y,t.orientation.z,t.orientation.w)),
              p(DirectX::XMVectorSet(t.position.x,t.position.y,t.position.z,0)) {}
        Transform(DirectX::FXMVECTOR rotation,DirectX::FXMVECTOR position):q(rotation),p(position){}
        Transform operator*(const Transform& b) const {
            using namespace DirectX;
            return {XMQuaternionMultiply(b.q,q),XMVectorAdd(p,XMVector3Rotate(b.p,q))};
        }
        Transform inverse() const {
            using namespace DirectX;
            auto inv=XMQuaternionConjugate(q);
            return {inv,XMVector3Rotate(XMVectorNegate(p),inv)};
        }
        XrPosef pose() const {
            using namespace DirectX;
            return {{XMVectorGetX(q),XMVectorGetY(q),XMVectorGetZ(q),XMVectorGetW(q)},
                    {XMVectorGetX(p),XMVectorGetY(p),XMVectorGetZ(p)}};
        }
    };

public:
    void add(XrSession session,XrSpace space,const XrPosef& offset) {
        spaces.insert_or_assign(space,Entry{session,offset});
    }
    void remove(XrSpace space) { spaces.erase(space); }
    void clearSession(XrSession session) {
        std::erase_if(spaces,[&](const auto& item){return item.second.session==session;});
    }
    using Offset=std::optional<XrPosef>;
    Offset find(XrSpace space) const {
        if(auto it=spaces.find(space);it!=spaces.end())return it->second.offset;
        return {};
    }

    // The runtime located (VIEW * offset). To obtain (VIEW * gaze * offset)
    // apply offset^-1 * gaze * offset on the right, or its inverse on the
    // left when the application chose the eye space as its reference.
    static void locate(const Offset& eye,const Offset& base,const Gaze& ray,
                       XrSpaceLocationFlags& flags,XrPosef& pose) {
        using namespace DirectX;
        if(!ray.ns || !(flags&XR_SPACE_LOCATION_ORIENTATION_VALID_BIT)){
            flags=0;
            pose={{0,0,0,1},{}};
            return;
        }
        // Shortest rotation from OpenXR forward (-Z) to the HMD-local ray.
        const auto& d=ray.direction;
        Transform gaze{XMQuaternionNormalize(XMVectorSet(d[1],-d[0],0,1-d[2])),XMVectorZero()};
        auto correction=[&](const XrPosef& value){
            Transform offset(value);
            return offset.inverse()*gaze*offset;
        };
        if(!(flags&XR_SPACE_LOCATION_POSITION_VALID_BIT))pose.position={};
        Transform result(pose);
        if(eye)result=result*correction(*eye);
        if(base)result=correction(*base).inverse()*result;
        pose=result.pose();
    }
};
}
