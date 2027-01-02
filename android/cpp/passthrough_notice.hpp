#pragma once
#include "geometry.hpp"

// One transient label for the current mix. Values 1..99 are percentages.
struct PassthroughNotice {
    static constexpr int off=0, overlays=100, arms=101, pure=102, unavailable=103;
    int label=off;
    int64_t until=0;

    static int describe(const VideoMix& mix,bool roomActive,bool armsActive) {
        if (mix.passthrough<=0)
            return !mix.arms ? off : armsActive ? arms : unavailable;
        if (!roomActive) return unavailable;
        if (mix.passthrough>=1) return mix.protectOverlay ? overlays : pure;
        return std::clamp(int(std::lround(mix.passthrough*100)),1,99);
    }
    void update(const VideoMix& mix,bool roomActive,bool armsActive,bool focused,int64_t now,bool adjusted=false) {
        const int next=describe(mix,roomActive,armsActive);
        if (!focused) until=0;
        else if (label!=next || (adjusted && next!=off)) until=now+1'100'000'000;
        label=next;
    }
    bool visible(int64_t now) const { return now<until; }
};
