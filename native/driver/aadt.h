#pragma once

#include "pvr1.hpp"

namespace pvr::aadt {
// The PC and headset interpolate this same grid in opposite directions.
// Omit nodes 1 and 31 of the original 32-interval grid on each axis.
inline constexpr unsigned nodes=31, color=2160, reference=5184;

inline unsigned snap(float uv) noexcept {
    if (!std::isfinite(uv)) uv=.5f;
    const auto stop=std::round(std::clamp(uv,0.f,1.f)*reference/25.f);
    return 25*std::clamp(unsigned(stop),61u,146u)+2;
}

constexpr int index(int i) noexcept {
    return i==0 ? 0 : i==30 ? 32 : i+1;
}

// Evaluate the static piecewise quadratic and the dynamic compression in
// integer units of 1/13824. At unit density each step shifts 15 whole pixels.
constexpr int fixed(int i) noexcept {
    const int n=index(i);
    return n<8 ? 27*n*n : n>24 ? 13824-27*(32-n)*(32-n) : 648*n-3456;
}

constexpr float gaze(unsigned center) noexcept {
    return (4*int(center)-3456)/13824.f;
}

constexpr float pixel(int i,unsigned center) noexcept {
    const int t=fixed(i);
    const int inside=std::clamp(t-(4*int(center)-6048),0,5184);
    return float(2*t+3*inside)/20.f;
}

struct Grid {
    // One constant per axis index. The VS combines x and y by vertex ID.
    struct Node { float x,y,uv,t; } axis[nodes];
    explicit Grid(pvr1::Crop center) noexcept {
        for (int i=0;i<int(nodes);++i)
            axis[i]={pixel(i,center.x)/1080.f-1,1-pixel(i,center.y)/1080.f,index(i)/32.f,fixed(i)/13824.f};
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
