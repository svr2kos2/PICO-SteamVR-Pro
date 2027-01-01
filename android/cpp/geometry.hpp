#pragma once
#ifdef __ANDROID__
#include "common.hpp"
#else
#include <openxr/openxr.h>
#endif
#include <algorithm>
#include <cmath>
#include <cstddef>
#include "eye_size.hpp"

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
    float uniform,openxrRotation,opacity,peripheralVrs,opaqueRequested;
};
static_assert(sizeof(Meta)==38*sizeof(float) && offsetof(Meta,eyes)==7*sizeof(float)
              && offsetof(Meta,openxrRotation)==34*sizeof(float) && offsetof(Meta,opacity)==35*sizeof(float)
              && offsetof(Meta,peripheralVrs)==36*sizeof(float) && offsetof(Meta,opaqueRequested)==37*sizeof(float));

struct VideoLayout {
    int width, height;              // Encoded canvas, one eye for VID4, SBS otherwise.
    int renderWidth, renderHeight;  // PC source per eye, possibly supersampled.
    float inner, outer;
    bool narrowAtlas=false;
    bool legend=false;
    bool tenBit=false;
};

struct Push {
    XrVector4f fov;
    XrQuaternionf rotation;
    XrVector4f optics,packing,crop,settings;
};
static_assert(sizeof(Push)==96 && offsetof(Push,optics)==32 && offsetof(Push,settings)==80);

// Local presentation controls are evaluated per draw, including repeated
// frames. They never mutate the decoder's latched FRM9 metadata.
struct VideoMix {
    float passthrough=0.f;
    float brightness=1.f;
    bool arms=false;
    bool protectOverlay=false;
    bool extended=false;
    // Only mode 3 (or a square canvas with no band) can ignore alpha.
    // Decide again on repeats: passthrough and brightness are display controls.
    bool canUseOpaque(const Meta& m,const VideoLayout& v,bool hasMask) const {
        return v.legend && m.opaqueRequested==1.f && !hasMask && !arms &&
               m.opacity==1.f && brightness==1.f && passthrough==0.f &&
               (extended || v.width==v.height);
    }
    void apply(Push& vid4) const {
        vid4.settings.x=brightness;
        vid4.settings.z*=1.f-passthrough;
        // Keep the separate RG8 mask (mode 1) and legacy video (mode 0).
        // Mode 2 uses inverse UI coverage. Mode 3 ignores a retiring band.
        if (extended && vid4.settings.w==0.f)
            vid4.settings.w=protectOverlay && passthrough>0 ? 2.f : 3.f;
    }
};

// Sampling and the pose reported to the compositor must describe the same rays.
// Both the wide and the detail layer use this pose, even on a repeated frame.
struct ProjectedEye {
    XrPosef pose;
    XrFovf fov;
    Push sampling;
};

inline ProjectedEye project(const Meta& m,const XrView& v,unsigned side,const VideoLayout& video,XrVector4f crop) {
    const auto& source=m.eyes[side];
    const auto invEye=inverse(source.orientation);
    const auto invHead=inverse(m.orientation);
    // The PC image already contains stereo parallax. Use the current view
    // position for submission, without shifting the decoded rays locally.
    ProjectedEye out{v.pose,v.fov,{}};
    auto& s=out.sampling;
    s.optics=source.fov;
    s.packing={m.focus[side].x,m.focus[side].y,video.width*(video.legend?1.f:.5f),float(video.height)};
    s.crop=crop;
    // VID4's sampling density is set by the mesh. Use z for the latched FRM9 opacity.
    s.settings={video.legend?2.f:m.uniform,float(side),video.legend?m.opacity:video.inner,video.outer};
    // The VID4 mesh is defined in the original source frustum. Delegate the
    // change in viewing direction to the compositor, including on repeats.
    if (video.legend || m.openxrRotation!=0.f) {
        // invEye * invHead is world -> source eye. Its inverse includes cant.
        out.pose.orientation=inverse(compose(invEye,invHead));
        const auto f=source.fov;
        out.fov={atanf(f.x),atanf(f.y),atanf(f.z),atanf(f.w)};
        s.fov=f;
        s.rotation={0,0,0,1};
    } else {
        const auto f=v.fov;
        s.fov={tanf(f.angleLeft),tanf(f.angleRight),tanf(f.angleUp),tanf(f.angleDown)};
        s.rotation=compose(invEye,compose(invHead,v.pose.orientation));
    }
    return out;
}

// Bound the latched FRM9 tile in the submitted eye's tangent plane. A reused
// decoder image keeps its original tile even as the display pose changes.
inline bool detailFov(const Push& wide,XrFovf& out,bool narrowAtlas=false) noexcept {
    const float u=wide.packing.x/3840.f,v=wide.packing.y/3552.f;
    const auto f=wide.fov,s=wide.optics;
    if (wide.settings.x!=0 || !(u>=0 && u<=.75f && v>=0 && v<=.75f) ||
        !(s.x<s.y && s.z>s.w && f.x<f.y && f.z>f.w) ||
        !std::isfinite(f.x) || !std::isfinite(f.y) || !std::isfinite(f.z) || !std::isfinite(f.w)) return false;

    // Undo only stream.vert's rotation. Roll can make any corner an extremum.
    const auto toView=inverse(wide.rotation);
    float left=f.y,right=f.x,up=f.w,down=f.z;
    // VID3 keeps the old focus grid and centre, with 1.25 layer pixels per
    // central atlas sample. The wider feathered shoulders belong to the shader.
    constexpr auto detail=projection::narrowPlan.detail;
    const float rx=narrowAtlas ? detail.width/(2*1.25f*7680.f) : .125f;
    const float ry=narrowAtlas ? detail.height/(2*1.25f*7104.f) : .125f;
    for (float x:{u+.125f-rx,u+.125f+rx}) for (float y:{v+.125f-ry,v+.125f+ry}) {
        const auto ray=rotate(toView,{s.x+(s.y-s.x)*x,s.z+(s.w-s.z)*y,-1.f});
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
