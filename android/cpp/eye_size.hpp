#pragma once
#include <openxr/openxr.h>
#include <algorithm>
#include <cmath>

namespace projection {
struct Size {
    uint32_t width, height;
    constexpr bool operator==(const Size&) const = default;
};
struct Sizes {
    Size limit, recommended, selected;
};

struct Layers {
    Size wide, detail;
};

// VID3 keeps the same two swapchain sizes as the 132.5% reference.
inline constexpr Layers narrowPlan{{2592,2400},{1592,1472}};

// VID4 reconstructs a fixed per-eye pixel grid. On the tested B3110,
// maxImageRect is smaller than the working full-frame projection. This
// opt-in experiment still obeys swapchain and Vulkan resource limits.
inline constexpr Layers legendPlan{{5184,5184},{}};
constexpr bool supportsLegend(const XrSystemGraphicsProperties& xr,Size vk) {
    return xr.maxLayerCount>=1 && xr.maxSwapchainImageWidth>=legendPlan.wide.width &&
        xr.maxSwapchainImageHeight>=legendPlan.wide.height && vk.width>=legendPlan.wide.width &&
        vk.height>=legendPlan.wide.height;
}

// Supersampling is performed on the PC. Bound both the requested size and
// the runtime-recommended fallback, independently of HEVC pixel dimensions.
constexpr Size layerLimit(Size runtime) {
    return {std::min(3840u,runtime.width),std::min(3552u,runtime.height)};
}
static_assert(layerLimit({7680,7104})==Size{3840,3552});
static_assert(layerLimit({3200,4096})==Size{3200,3552});
static_assert(layerLimit({4160,2400})==Size{3840,2400});

// Both views share one two-layer image. Limits are per layer, not side-by-side.
inline Sizes choose(const XrViewConfigurationView (&eyes)[2],
                    const XrSystemGraphicsProperties& xr, Size vk, int renderW, int renderH) {
    const Size limit=layerLimit({
        std::min({eyes[0].maxImageRectWidth,eyes[1].maxImageRectWidth,xr.maxSwapchainImageWidth,vk.width}),
        std::min({eyes[0].maxImageRectHeight,eyes[1].maxImageRectHeight,xr.maxSwapchainImageHeight,vk.height})
    });
    const Size recommended{
        std::min(eyes[0].recommendedImageRectWidth,limit.width),
        std::min(eyes[0].recommendedImageRectHeight,limit.height)
    };
    // Foveated pictures can decode to fewer pixels than the full-resolution eye.
    const Size target{std::min(uint32_t(renderW),limit.width),std::min(uint32_t(renderH),limit.height)};
    return {limit,recommended,target};
}

// VID1 packs a quarter of each axis densely. Derive the local density
// from the real coded extent after rounding and the transport cap.
inline Layers layers(Sizes sizes,Size encoded,float inner,float outer,uint32_t maxLayers,bool narrowAtlas=false) {
    if (narrowAtlas) {
        if (maxLayers<2 || sizes.limit.width<narrowPlan.wide.width || sizes.limit.height<narrowPlan.wide.height)
            return {sizes.selected,{}};
        return narrowPlan;
    }
    if (!(inner>outer && outer>0) || maxLayers<2) return {sizes.selected,{}};
    const float density=.25f*inner+.75f*outer;
    auto aligned=[](float pixels) { return uint32_t(std::ceil(pixels/8))*8; };
    auto wide=[&](uint32_t px,uint32_t recommended,uint32_t selected) {
        return std::min(selected,std::max(recommended,aligned(px*outer/density)));
    };
    auto detail=[&](uint32_t px,uint32_t selected,uint32_t limit) {
        // Leave 25% headroom for reprojection and rotated tile bounds.
        const float samples=.25f*px*inner/density;
        return std::min(limit,aligned(std::max(.25f*selected,1.25f*samples)));
    };
    const auto [limit,recommended,selected]=sizes;
    return {{wide(encoded.width,recommended.width,selected.width),
             wide(encoded.height,recommended.height,selected.height)},
            {detail(encoded.width,selected.width,limit.width),
             detail(encoded.height,selected.height,limit.height)}};
}
} // namespace projection
