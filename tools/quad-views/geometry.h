#pragma once

#include "pvr1.hpp"

namespace psvrp_quad {
struct Size {
    std::uint32_t width, height;
};

struct Geometry {
    Size wide, detail;
    std::uint32_t render{}; // Application's AADT grid. Zero for the legacy Atlas.
    constexpr Size strip() const noexcept {
        return {2*(wide.width+detail.width),std::max(wide.height,detail.height)};
    }
    constexpr std::uint32_t left(unsigned i) const noexcept {
        return i<2 ? i*wide.width : 2*wide.width+(i-2)*detail.width;
    }
};

// Eye-local tangent UVs. The projection sent to the game is independent of
// the quantized AADT centre, including after a live encoder size change.
struct Region {
    float x,y,width,height,u,v;
};
// A projected rectangle can extend past either edge. Keep its scale and
// only clip the part sampled by the compositor. Reject singular projections.
inline bool validAppAxis(float origin,float size) noexcept {
    return size>=1.e-6f && size<=2.f && origin<1 && origin+size>0;
}
inline pvr1::Crop legacyCrop(const Region& region) noexcept {
    auto crop=[](float uv,float scale){
        return 36u*uint32_t(std::round((std::clamp(uv,.125f,.875f)-.125f)*scale/36.f));
    };
    return {crop(region.u,3840),crop(region.v,3552)};
}
inline Region regionAt(float u,float v,std::uint32_t render) noexcept {
    u=std::clamp(u,0.f,1.f);
    v=std::clamp(v,0.f,1.f);
    // Align game texels to the initial 1:1 grid. Every VID4 side is a
    // multiple of 24, so both the width and its half are integers.
    if(!render)return {0,0,.25f,.25f,u,v};
    const auto side=render/3;
    const auto origin=[&](float uv) {
        return std::clamp(std::round(uv*render)-side/2,0.f,float(render-side))/render;
    };
    return {origin(u),origin(v),1.f/3,1.f/3,u,v};
}

inline bool validRegion(const Region& r,std::uint32_t render) noexcept {
    if(!(r.u>=0 && r.u<=1 && r.v>=0 && r.v<=1))return false;
    const auto expected=regionAt(r.u,r.v,render);
    return r.x==expected.x && r.y==expected.y && r.width==expected.width && r.height==expected.height;
}

// Round once to the nearest 8 pixels, with ties going up.
inline constexpr Size scaled(Size size, std::uint32_t density, std::uint32_t divisor) noexcept {
    const auto axis = [&](std::uint32_t pixels) {
        return (pixels * density + 4 * divisor) / (8 * divisor) * 8;
    };
    return {axis(size.width),axis(size.height)};
}

// Only accept a known grid, never arbitrary texture dimensions from a peer.
// Allow extra room around the central quarter for blending the AADT inset.
inline constexpr Geometry aadtGeometry(std::uint32_t render) noexcept {
    const auto tier=aadt_profile::profile(render);
    if(!tier.valid())return {};
    return {scaled({render,render},tier.outer,1000),{render/3,render/3},render};
}

// Per-eye recommendations. A zero result disables quad views for this session.
inline constexpr Geometry geometry(const pvr1::VideoConfig& video) noexcept {
    if (!video.valid() || !video.dynamic() || video.narrow()) return {};
    if (video.aadt()) return aadtGeometry(video.render_width);
    const Size size{video.render_width,video.render_height};
    return {scaled(size,video.outer_permille,1000),scaled(size,video.inner_permille,4000)};
}

inline constexpr Geometry applicationGeometry(const Geometry& startup, std::uint32_t render) noexcept {
    if (startup.render==render) return startup;
    return startup.render ? aadtGeometry(render) : Geometry{};
}
} // namespace psvrp_quad
