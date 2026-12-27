#pragma once
#include <cstdint>

namespace texture_probe {
// Same sizes for the two eyes so dimensions alone cannot identify a view.
inline constexpr uint32_t width[4]{768,768,416,416}, height[4]{672,672,352,352};
inline constexpr uint32_t left[4]{0,768,1536,1952};
inline constexpr uint32_t packedWidth=left[3]+width[3];

// The probe paints synchronously on one thread. Only the quad integration
// run sets a frame number. Both graphics backends draw the same rectangles
// so verify.cpp can decode the four frame IDs after video compression.
struct QuadPattern {
    struct Rect { uint32_t x, w, h; } views[4]{};
    uint32_t frame{}, firstView{};
    static constexpr uint32_t colors[4]={0x143064,0x301464,0xff0000,0x00ff00};

    template<class Fill>
    void draw(uint32_t count, Fill fill) const {
        for (uint32_t i=firstView;i<firstView+count;++i) {
            const auto [x,w,h]=views[i];
            fill(x,0,w,h,colors[i]);
            // Wide views carry two copies so one remains outside the inset.
            auto code=[&](uint32_t top,uint32_t bottom) {
                for (unsigned k=0;k<8;++k) {
                    const auto l=w*(4+k)/16, r=w*(5+k)/16;
                    fill(x+l,h*top/100,r-l,h*bottom/100-h*top/100,
                         (frame>>k)&1 ? 0xffffffu : 0u);
                }
            };
            if (i<2) { code(6,12); code(88,94); }
            else code(68,76);
            // A moving stripe away from the frame digits and center sample.
            fill(x+(frame*7)%(w-w/16),h/4,w/16,h/16,0x00ffffu);
        }
    }
};
inline QuadPattern quadPattern;
}
