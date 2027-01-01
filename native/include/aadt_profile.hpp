#pragma once

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>

// Shared by the SteamVR driver and the headset. All sizes describe one eye.
namespace aadt_profile {
using std::uint32_t;
inline constexpr std::array<uint32_t,8> sizes{1728,1920,2208,2592,3120,3480,4320,5184};

struct Profile {
    uint32_t render, color, width, height, outer;
    uint32_t step, bias, first, last;

    constexpr bool valid() const noexcept { return render!=0; }
    constexpr bool validCanvas(uint32_t w,uint32_t h) const noexcept {
        return valid() && w==width && (h==height || h==width);
    }
    constexpr bool planarCanvas(uint32_t w,uint32_t h) const noexcept {
        return valid() && render<=3120 && w==3*width && h==height;
    }
    constexpr bool validFocus(uint32_t x) const noexcept {
        return valid() && x>=first && x<=last && x%step==bias;
    }
    uint32_t snap(float uv) const noexcept {
        if (!valid()) return 0;
        if (!std::isfinite(uv)) uv=.5f;
        const auto k=uint32_t(std::round(std::clamp(uv,0.f,1.f)*render/step));
        return std::clamp(k*step+bias,first,last);
    }
};

constexpr Profile profile(uint32_t render) noexcept {
    bool supported=false;
    for (auto size:sizes) if (size==render) supported=true;
    if (!supported) return {};
    const bool lowTier=render<3000;
    const auto color=lowTier ? render/2 : render*5/12;
    constexpr auto align64=[](uint32_t n){ return (n+63)/64*64; };
    // The bias makes the unit-density region shift by whole colour pixels.
    const auto step=lowTier ? 5u : 25u;
    const auto bias=lowTier ? color%5 : (render==5184 ? 2u : 0u);
    // Intersect the quantization lattice with [7R/24, 17R/24].
    const auto first=(7*render/24-bias+step-1)/step*step+bias;
    const auto last=(17*render/24-bias)/step*step+bias;
    return {render,color,align64(color),align64(color+(color+2)/3+256),lowTier?600u:400u,
            step,bias,first,last};
}
} // namespace aadt_profile
