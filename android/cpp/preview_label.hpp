#pragma once
#include "geometry.hpp"

// One physical quad in LOCAL per label. Only its projection differs by eye.
struct PreviewLabel {
    XrPosef pose;
    float height;
};

inline XrPosef previewCompose(XrPosef a,XrPosef b) {
    const auto offset=rotate(a.orientation,b.position);
    return {compose(a.orientation,b.orientation),
            {a.position.x+offset.x,a.position.y+offset.y,a.position.z+offset.z}};
}

inline XrPosef previewEyeFromWorld(XrPosef eye) {
    const auto q=inverse(eye.orientation);
    const auto p=eye.position;
    return {q,rotate(q,{-p.x,-p.y,-p.z})};
}

inline PreviewLabel previewLabel(XrVector3f object,XrVector3f head,float clearance) {
    const float x=head.x-object.x,z=head.z-object.z;
    const float horizontal=std::hypot(x,z);
    const float distance=std::hypot(horizontal,head.y-object.y);
    const float height=std::clamp(distance*.043f,.023f,.32f);
    object.y+=clearance+height*.6f;

    // The texture's front is +Z. Yaw about world up, then pitch about
    // local X towards the head from the actual (raised) label centre.
    const float y=head.y-object.y;
    const float yaw=horizontal>0 ? .5f*std::atan2(x,z) : 0.f;
    const float pitch=y!=0 ? -.5f*std::atan2(y,horizontal) : 0.f;
    const auto facing=compose({0,std::sin(yaw),0,std::cos(yaw)},
                              {std::sin(pitch),0,0,std::cos(pitch)});
    return {{facing,object},height};
}
