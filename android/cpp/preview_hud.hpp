#pragma once
#include <array>
#include "geometry.hpp"

// Hold downward only while tracking is continuous. Require a level look first,
// so opening a preview while adjusting the headset cannot immediately close it.
struct PreviewExit {
    bool armed=false;
    XrTime since=0,last=0;

    float update(XrTime time,bool active,float forwardY) {
        if (!active || time<=last || time-last>200000000LL) since=0;
        last=time;
        if (!active) {
            armed=false;
            return 0;
        }
        if (forwardY>-.65f) armed=true;
        if (!armed || forwardY>-.84f) since=0;
        else if (!since) since=time;
        return since ? std::min(1.f,float(time-since)/1500000000.f) : 0.f;
    }
};

// Project a head-relative 896:152 card through the actual asymmetric eye
// frusta. This keeps the text at a comfortable depth on canted displays.
inline std::array<XrVector2f,4> previewCard(const XrView& eye,const XrPosef& head) {
    const auto f=eye.fov;
    const float l=tanf(f.angleLeft),r=tanf(f.angleRight),b=tanf(f.angleDown),t=tanf(f.angleUp);
    const auto h=head.position,e=eye.pose.position;
    std::array<XrVector2f,4> corners{};
    for (int i=0;i<4;++i) {
        auto v=rotate(head.orientation,{i&1?.448f:-.448f,i&2?-.405f:-.557f,-1.35f});
        auto p=rotate(inverse(eye.pose.orientation),{v.x+h.x-e.x,v.y+h.y-e.y,v.z+h.z-e.z});
        corners[i]={2.f*(-p.x/p.z-l)/(r-l)-1.f,2.f*(-p.y/p.z-b)/(t-b)-1.f};
    }
    return corners;
}
