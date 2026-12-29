#pragma once
#include "channel.h"
// The OpenVR test scene already has vr::HmdMatrix34_t from openvr.h.
// Use that definition when sharing projection math with the client API.
#ifndef _OPENVR_API
#include <openvr_driver.h>
#endif

namespace pvr {

// Host XRF1 in the native HEVC trailer. The eye poses map eye space into
// the original head frame; neither driver tracking nor frame poses change.
struct EyeProjection {
    float left, right, up, down;
    float tx, ty, tz, x, y, z, w;

    bool valid() const {
        auto tangent=[](float f) { return f >= .05f && f <= 5.f; };
        const auto norm = x*x + y*y + z*z + w*w;
        return tangent(-left) && tangent(right) && tangent(up) && tangent(-down) &&
               std::abs(tx)<=.2f && std::abs(ty)<=.2f && std::abs(tz)<=.2f &&
               norm>=.99f && norm<=1.01f;
    }

    void raw(float *l, float *r, float *t, float *b) const {
        // Valve's GetProjectionRaw calls the -Y edge "top" and +Y "bottom".
        *l=left; *r=right; *t=down; *b=up;
    }

    vr::HmdRect2_t rawRect() const {
        return {{left,down},{right,up}};
    }

    vr::HmdMatrix34_t eyeToHead() const {
        const float k=2.f/(x*x+y*y+z*z+w*w);
        return {{{1-k*(y*y+z*z), k*(x*y-w*z), k*(x*z+w*y), tx},
                 {k*(x*y+w*z), 1-k*(x*x+z*z), k*(y*z-w*x), ty},
                 {k*(x*z-w*y), k*(y*z+w*x), 1-k*(x*x+y*y), tz}}};
    }
};

struct StereoProjection {
    uint32_t magic{};
    EyeProjection eyes[2]{};
    bool measured() const { return magic==0x31465258u; } // XRF1

    float separation() const {
        const float x=eyes[1].tx-eyes[0].tx, y=eyes[1].ty-eyes[0].ty, z=eyes[1].tz-eyes[0].tz;
        return std::sqrt(x*x+y*y+z*z);
    }

    static StereoProjection from(const pvr1::Eyes& data) {
        return {pvr1::xrf1, {std::bit_cast<EyeProjection>(data[0]), std::bit_cast<EyeProjection>(data[1])}};
    }
};
static_assert(sizeof(EyeProjection)==44);

// Lab ViewProbe, B3110 / PICO OS 6.3.1. This is the direct-render camera
// from renderEye(), not an image warp. The fitted centres are in each eye's
// local axes. Preserve the eye rotations and the head's tracking origin.
inline std::optional<StereoProjection> calibratedProjection(const StereoProjection& native) {
    struct Model { float sx,sy,ox,oy,centre[3]; };
    static constexpr Model models[2]{
        {.962685565f,.963200513f, .008416151f,-.000468857f,{ .008533956f,-.001276519f,-.052117201f}},
        {.963148062f,.963987157f,-.004041030f,-.001257750f,{-.009393210f,-.001727617f,-.050732470f}},
    };
    if (!native.measured()) return {};
    auto out=native;
    for (int side=0;side<2;++side) {
        auto& e=out.eyes[side];
        const auto& c=models[side];
        const auto transform=e.eyeToHead();
        auto shift=[&](int i) {
            const auto& r=transform.m[i];
            return r[0]*c.centre[0]+r[1]*c.centre[1]+r[2]*c.centre[2];
        };
        e.left=(e.left-c.ox)/c.sx;
        e.right=(e.right-c.ox)/c.sx;
        e.up=(e.up-c.oy)/c.sy;
        e.down=(e.down-c.oy)/c.sy;
        e.tx+=shift(0);
        e.ty+=shift(1);
        e.tz+=shift(2);
        if (!e.valid()) return {};
    }
    const float separation=out.eyes[1].tx-out.eyes[0].tx;
    if (!(separation>=.04f && separation<=.09f)) return {};
    return out;
}
} // namespace pvr
