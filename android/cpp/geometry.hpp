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
        return m.opaqueRequested==1.f && !hasMask && !arms &&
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
    s.packing={m.focus[side].x,m.focus[side].y,float(video.width),float(video.height)};
    s.crop=crop;
    // VID4's sampling density is set by the mesh. Use z for the latched FRM9 opacity.
    s.settings={2.f,float(side),m.opacity,video.outer};
    // The VID4 mesh is defined in the original source frustum. Delegate the
    // change in viewing direction to the compositor, including on repeats.
    // invEye * invHead is world -> source eye. Its inverse includes cant.
    out.pose.orientation=inverse(compose(invEye,invHead));
    const auto f=source.fov;
    out.fov={atanf(f.x),atanf(f.y),atanf(f.z),atanf(f.w)};
    s.fov=f;
    s.rotation={0,0,0,1};
    return out;
}
