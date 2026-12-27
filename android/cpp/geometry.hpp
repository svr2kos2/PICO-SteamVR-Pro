#pragma once
#ifdef __ANDROID__
#include "common.hpp"
#else
#include <openxr/openxr.h>
#endif
#include <algorithm>
#include <cmath>
#include <cstddef>

inline XrQuaternionf inverse(XrQuaternionf q) {
    float inv=1.f/std::sqrt(q.x*q.x+q.y*q.y+q.z*q.z+q.w*q.w);
    return {-q.x*inv,-q.y*inv,-q.z*inv,q.w*inv};
}
inline XrQuaternionf compose(XrQuaternionf a,XrQuaternionf b) {
    return {a.w*b.x+b.w*a.x+a.y*b.z-a.z*b.y,
            a.w*b.y+b.w*a.y+a.z*b.x-a.x*b.z,
            a.w*b.z+b.w*a.z+a.x*b.y-a.y*b.x,
            a.w*b.w-a.x*b.x-a.y*b.y-a.z*b.z};
}
inline XrVector3f rotate(XrQuaternionf q,XrVector3f p) {
    auto a=compose(compose(q,{p.x,p.y,p.z,0}),{-q.x,-q.y,-q.z,q.w});
    return {a.x,a.y,a.z};
}

// Float layout shared with FrameMetadata.kt, keyed by the decoder image PTS.
struct SourceEye {
    XrVector4f fov;
    XrVector3f position;
    XrQuaternionf orientation;
};
static_assert(sizeof(SourceEye)==11*sizeof(float));
struct Meta {
    XrVector3f position;
    XrQuaternionf orientation;
    SourceEye eyes[2];
    XrVector2f focus[2];
    float uniform;
};
static_assert(sizeof(Meta)==34*sizeof(float) && offsetof(Meta,eyes)==7*sizeof(float));

struct VideoLayout {
    int width, height;              // Encoded stereo image, including both eyes.
    int renderWidth, renderHeight;  // PC source per eye, possibly supersampled.
    float inner, outer;
};

struct Push {
    XrVector4f fov;
    XrQuaternionf rotation;
    XrVector4f eye,optics,packing,crop,settings;
};
static_assert(sizeof(Push)==112);

inline Push project(const Meta& m,const XrView& v,unsigned side,const VideoLayout& video,XrVector4f crop) {
    const auto& source=m.eyes[side];
    const auto invEye=inverse(source.orientation);
    const auto invHead=inverse(m.orientation);
    const auto a=m.position,b=v.pose.position,e=source.position;
    auto h=rotate(invHead,{b.x-a.x,b.y-a.y,b.z-a.z});
    auto p=rotate(invEye,{h.x-e.x,h.y-e.y,h.z-e.z});
    const auto f=v.fov;
    return {{tanf(f.angleLeft),tanf(f.angleRight),tanf(f.angleUp),tanf(f.angleDown)},
            compose(invEye,compose(invHead,v.pose.orientation)),{p.x,p.y,p.z,float(side)},
            source.fov,{m.focus[side].x,m.focus[side].y,video.width*.5f,float(video.height)},
            crop,{m.uniform,1.f/6.f,video.inner,video.outer}};
}

// Bound the latched FRM9 tile in the current eye's tangent plane. A reused
// decoder image keeps its original tile even as the display pose changes.
inline bool detailFov(const Push& wide,XrFovf& out) noexcept {
    const float u=wide.packing.x/3840.f,v=wide.packing.y/3552.f;
    const auto f=wide.fov,s=wide.optics;
    if (wide.settings.x!=0 || !(u>=0 && u<=.75f && v>=0 && v<=.75f) ||
        !(s.x<s.y && s.z>s.w && f.x<f.y && f.z>f.w) ||
        !std::isfinite(f.x) || !std::isfinite(f.y) || !std::isfinite(f.z) || !std::isfinite(f.w)) return false;

    // Undo stream.frag's translation on the source plane at unit scale,
    // then undo stream.vert's rotation. Roll can make any corner an extremum.
    const float k=wide.settings.y,depth=1.f+wide.eye.z*k;
    if (!(depth>1e-5f)) return false;
    const auto toView=inverse(wide.rotation);
    float left=f.y,right=f.x,up=f.w,down=f.z;
    for (float x:{u,u+.25f}) for (float y:{v,v+.25f}) {
        const auto ray=rotate(toView,{s.x+(s.y-s.x)*x-wide.eye.x*k,
                                      s.z+(s.w-s.z)*y-wide.eye.y*k,-depth});
        if (!(ray.z < -1e-5f)) return false;
        const float tx=ray.x/-ray.z,ty=ray.y/-ray.z;
        if (!std::isfinite(tx) || !std::isfinite(ty)) return false;
        left=std::min(left,tx);
        right=std::max(right,tx);
        up=std::max(up,ty);
        down=std::min(down,ty);
    }
    left=std::max(left,f.x);
    right=std::min(right,f.y);
    up=std::min(up,f.z);
    down=std::max(down,f.w);
    if (!(right-left>1e-5f && up-down>1e-5f)) return false;
    out={atanf(left),atanf(right),atanf(up),atanf(down)};
    return true;
}
