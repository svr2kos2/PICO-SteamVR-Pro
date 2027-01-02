#pragma once
#include "geometry.hpp"

// Follow the head in LOCAL space. Apply the HUD offset after smoothing so
// turns sweep an arc around the viewer instead of cutting through the near field.
class PassthroughFollow {
    XrTime last=0;
    XrPosef filtered{};

    static XrQuaternionf slerp(XrQuaternionf a,XrQuaternionf b,float t) {
        float dot=a.x*b.x+a.y*b.y+a.z*b.z+a.w*b.w;
        if (dot<0) { b={-b.x,-b.y,-b.z,-b.w}; dot=-dot; }
        float u=1-t,v=t;
        if (dot<.9995f) {
            const float theta=std::acos(dot),denom=std::sin(theta);
            u=std::sin(u*theta)/denom;
            v=std::sin(v*theta)/denom;
        }
        const XrQuaternionf q{u*a.x+v*b.x,u*a.y+v*b.y,u*a.z+v*b.z,u*a.w+v*b.w};
        const float k=1.f/std::sqrt(q.x*q.x+q.y*q.y+q.z*q.z+q.w*q.w);
        return {q.x*k,q.y*k,q.z*k,q.w*k};
    }
public:
    void reset() { last=0; }

    XrPosef update(const XrPosef& head,XrTime display) {
        if (!last || display<=last || display-last>150'000'000) {
            filtered=head;
        } else {
            // Measured turn-to-rest half-life in the system dial recording.
            const float t=1.f-std::exp2(-float(display-last)/210'000'000.f);
            filtered.orientation=slerp(filtered.orientation,head.orientation,t);
            auto& p=filtered.position;
            p.x+=t*(head.position.x-p.x);
            p.y+=t*(head.position.y-p.y);
            p.z+=t*(head.position.z-p.z);
        }
        last=display;
        auto pose=filtered;
        const auto offset=rotate(pose.orientation,{0,.516f,-1.35f});
        pose.position.x+=offset.x;
        pose.position.y+=offset.y;
        pose.position.z+=offset.z;
        return pose;
    }
};
