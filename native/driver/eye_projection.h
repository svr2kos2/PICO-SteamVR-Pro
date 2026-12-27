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
} // namespace pvr
