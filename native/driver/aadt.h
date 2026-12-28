#pragma once

#include "pvr1.hpp"

namespace pvr::aadt {
// The PC and headset interpolate this same grid in opposite directions.
// Omit nodes 1 and 31 of the original 32-interval grid on each axis.
inline constexpr unsigned nodes=31;

constexpr int index(int i) noexcept {
    return i==0 ? 0 : i==30 ? 32 : i+1;
}

// At the grid knots the fixed quadratic is exact in units of 1/512.
constexpr int fixed(int i) noexcept {
    const int n=index(i);
    return n<8 ? n*n : n>24 ? 512-(32-n)*(32-n) : 24*n-128;
}

constexpr float gaze(const aadt_profile::Profile& tier,unsigned center) noexcept {
    return (6*center-tier.render)/(4.f*tier.render);
}

constexpr float pixel(const aadt_profile::Profile& tier,int i,unsigned center) noexcept {
    // Measure the intersection with [gaze - 3/16, gaze + 3/16] in units
    // of 1/(512*R). Combining the slopes with C/R gives 6/15 or 4/15
    // outside, and 10/15 inside. Keep the unit-density phase exact.
    const int r=int(tier.render), t=fixed(i)*r;
    const int inside=std::clamp(t-768*int(center)+224*r,0,192*r);
    const int outer=tier.outer==600 ? 6 : 4;
    return float(outer*t+(10-outer)*inside)/(15*512);
}

struct Grid {
    // One constant per axis index. The VS combines x and y by vertex ID.
    struct Node { float x,y,uv,t; } axis[nodes];
    Grid(const aadt_profile::Profile& tier,pvr1::Crop center) noexcept {
        const float half=tier.color*.5f;
        for (int i=0;i<int(nodes);++i)
            axis[i]={pixel(tier,i,center.x)/half-1,1-pixel(tier,i,center.y)/half,index(i)/32.f,fixed(i)/512.f};
    }
};

constexpr auto triangles() noexcept {
    std::array<uint16_t,(nodes-1)*(nodes-1)*6> result{};
    unsigned next=0;
    for (unsigned y=0;y<nodes-1;++y) for (unsigned x=0;x<nodes-1;++x) {
        const auto p=y*nodes+x;
        for (auto v:{p,p+1,p+nodes,p+nodes,p+1,p+nodes+1}) result[next++]=uint16_t(v);
    }
    return result;
}
} // namespace pvr::aadt
