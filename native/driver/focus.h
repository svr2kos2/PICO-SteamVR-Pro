#pragma once

#include "eye_projection.h"
#include "aadt.h"

namespace pvr {
// Immutable for one texture submission. A zero timestamp denotes a fallback
// position. Uniform frames never consult gaze.
struct Focus {
    pvr1::Crop eye[2]{{1440,1332},{1440,1332}};
    uint64_t ns{};
};

// OpenVR accepts a single HMD-local ray. Keep it unquantized, before the
// Atlas projection, edge clamp and crop rounding applied separately per eye.
struct HeadGaze {
    float x{}, y{}, z{-1};
    uint32_t tick{}; // PVR1 receipt time, not the later SteamVR update time.
    uint64_t ns{};
};

inline HeadGaze headGaze(pvr1::Header& header, const Pose& pose, uint32_t now) noexcept {
    auto& words=header.gaze;
    auto read=[&](size_t i) {
        return pvr1::Atomic(words[i]).load(std::memory_order_acquire);
    };
    const auto before=read(0);
    if (before&1u) return {};
    const auto tick=read(1);
    const uint64_t ns=read(2) | (uint64_t(read(3))<<32);
    float g[4]{};
    float norm=0;
    for (int i=0;i<4;++i) {
        g[i]=std::bit_cast<float>(read(i+4));
        norm+=g[i]*g[i];
    }
    if (read(0)!=before || !ns || ns>INT64_MAX || now-tick>90u ||
        !(norm>=.999f && norm<=1.001f)) return {};

    // Both orientations are world-space xyzw. Transform gaze by the inverse
    // supplied head pose, then rotate -Z.
    const auto& h=pose.xyzw;
    const float x=h[3]*g[0]-h[0]*g[3]-h[1]*g[2]+h[2]*g[1];
    const float y=h[3]*g[1]-h[1]*g[3]-h[2]*g[0]+h[0]*g[2];
    const float z=h[3]*g[2]-h[2]*g[3]-h[0]*g[1]+h[1]*g[0];
    const float w=h[3]*g[3]+h[0]*g[0]+h[1]*g[1]+h[2]*g[2];
    const float dx=-2*(x*z+w*y), dy=2*(w*x-y*z), dz=2*(x*x+y*y)-1;
    if (!(dz<-.1f) || !std::isfinite(dx) || !std::isfinite(dy)) return {};
    return {dx,dy,dz,tick,ns};
}

// Only the ordinary stereo encoder owns this history. The held value is a
// grid cell, never an older gaze ray, sample timestamp or pose.
struct FocusHistory {
    Focus previous{};
    uint64_t epoch{};
    uint32_t tick{},render{};
    float margin{};

    uint32_t snap(const aadt_profile::Profile& tier,float uv,uint32_t held) const noexcept {
        // Profile::snap applies its pixel bias AFTER rounding the cell number.
        // Reverse it before testing the original half-cell boundary.
        if (previous.ns && tier.validFocus(held) &&
            std::abs(uv*tier.render-float(held-tier.bias)) <= (.5f+margin)*tier.step)
            return held;
        return tier.snap(uv);
    }
};

inline Focus projectFocus(const HeadGaze& ray, const StereoProjection& optics,
                          const aadt_profile::Profile& tier={},const FocusHistory* history=nullptr) noexcept {
    // Legacy layouts retain their fixed virtual coordinates at every resolution.
    auto origin=[](float uv, float dimension) {
        return uint32_t(std::round((std::clamp(uv,.125f,.875f)-.125f)*dimension/36))*36;
    };
    Focus result;
    result.ns=ray.ns;
    for (int side=0;side<2;++side) {
        const auto& eye=optics.eyes[side];
        const auto m=eye.eyeToHead();
        // Directions have no translation component, including the IPD.
        auto local=[&](int j) { return m.m[0][j]*ray.x+m.m[1][j]*ray.y+m.m[2][j]*ray.z; };
        const auto d=-local(2);
        if (!(d>.1f)) {
            if (!tier.valid()) return {};
            const auto c=tier.snap(.5f);
            return {{{c,c},{c,c}},0};
        }
        const float u=(local(0)/d-eye.left)/(eye.right-eye.left);
        const float v=(eye.up-local(1)/d)/(eye.up-eye.down);
        if (!tier.valid()) result.eye[side]={origin(u,3840),origin(v,3552)};
        else if (history) {
            const auto& held=history->previous.eye[side];
            result.eye[side]={history->snap(tier,u,held.x),history->snap(tier,v,held.y)};
        } else result.eye[side]={tier.snap(u),tier.snap(v)};
    }
    return result;
}

inline Focus captureFocus(pvr1::Header& header, const Pose& pose,
                          const StereoProjection& optics, uint32_t now, bool narrow=false,
                          const aadt_profile::Profile& tier={},FocusHistory* history=nullptr,
                          float margin=0,uint64_t epoch=0) noexcept {
    const auto ray=headGaze(header,pose,now);
    const bool enabled=history && tier.valid() && ray.ns && margin>0 && margin<=.5f;
    if (history && (!enabled || history->epoch!=epoch || history->render!=tier.render ||
                    history->margin!=margin || ray.ns<history->previous.ns || ray.tick-history->tick>90u))
        *history={};
    if (ray.ns) {
        const auto tracked=projectFocus(ray,optics,tier,enabled?history:nullptr);
        if (enabled) *history={tracked,epoch,ray.tick,tier.render,margin};
        if (tracked.ns) return tracked;
    }
    // With canted eyes the middle of either texture can miss a head-forward
    // target. The narrow fallback projects head-local -Z without reporting gaze.
    return (narrow || tier.valid()) ? projectFocus(HeadGaze{},optics,tier) : Focus{};
}
} // namespace pvr
