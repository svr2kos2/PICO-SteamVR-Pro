#pragma once

#include "pvr1.hpp"

namespace psvrp_quad {
struct Size {
    std::uint32_t width, height;
};

struct Geometry {
    Size wide, detail;
    constexpr Size strip() const noexcept {
        return {2*(wide.width+detail.width),std::max(wide.height,detail.height)};
    }
    constexpr std::uint32_t left(unsigned i) const noexcept {
        return i<2 ? i*wide.width : 2*wide.width+(i-2)*detail.width;
    }
};

// Per-eye recommendations. A zero result disables quad views for this session.
inline constexpr Geometry geometry(const pvr1::VideoConfig& video) noexcept {
    if (!video.valid() || !video.dynamic() || video.narrow() || video.aadt()) return {};

    // Round once to the nearest 8 pixels, with ties going up. Apply the
    // transport cap only when packing the Atlas, preserving supersampling.
    const auto scaled = [&](std::uint32_t density, std::uint32_t divisor) {
        const auto axis = [&](std::uint32_t pixels) {
            return (pixels * density + 4 * divisor) / (8 * divisor) * 8;
        };
        return Size{axis(video.render_width), axis(video.render_height)};
    };
    // The wide view spans the entire frustum. The inset spans one quarter
    // of each tangent-space axis, matching the Atlas's 960 x 888 crop.
    return {scaled(video.outer_permille, 1000), scaled(video.inner_permille, 4000)};
}
} // namespace psvrp_quad
