#pragma once
#include <openxr/openxr.h>
#include <algorithm>
#include <cmath>
#include <optional>

// The primary floor measurement. Heights are in unshifted LOCAL.
// The provider has already required the FLOOR label and upward facing
// orientation. Never interpret a table or simply the lowest point as ground.
class FloorCheck {
    static constexpr XrTime ms=1000000;
    XrTime first{},previous{},deadline{};
    float sum{},low{},high{};
    unsigned count{};
    std::optional<float> verified;

public:
    bool pending(XrTime t) const {
        return !verified && (!deadline || t<deadline);
    }
    // A focus transition at startup can consume several seconds while the
    // plane provider is paused. Allow time for warm-up and three real queries.
    void begin(XrTime t) {
        if (!deadline) deadline=t+15000*ms;
    }
    void pause() { count=0; }
    void resume() { if (!verified) { pause(); deadline=0; } }
    void reset() { *this={}; }
    // Require a large, unambiguous horizontal patch on three independent
    // queries. A stable snapshot is latched, never followed frame-by-frame.
    template<class Planes>
    std::optional<float> sample(const Planes& planes,XrTime t) {
        if (!deadline || !pending(t)) return {};
        std::optional<float> y;
        float area=0,minimum=0,maximum=0;
        for (const auto& p:planes) {
            if (!(std::abs(p.y)<=100 && p.width>=.6f && p.height>=.6f &&
                  p.width<=100 && p.height<=100 && p.width*p.height>=1.f)) continue;
            if (!y) minimum=maximum=p.y;
            minimum=std::min(minimum,p.y);
            maximum=std::max(maximum,p.y);
            if (maximum-minimum>.04f) { count=0; return {}; }
            if (p.width*p.height>area) { area=p.width*p.height; y=p.y; }
        }
        if (!y) { count=0; return {}; }
        if (count && t-previous<300*ms) return {};
        if (!count || t-previous>2500*ms || std::max(high,*y)-std::min(low,*y)>.015f) {
            first=t; count=0; sum=0; low=high=*y;
        }
        previous=t;
        low=std::min(low,*y);
        high=std::max(high,*y);
        sum+=*y;
        ++count;
        if (count<3 || t-first<1500*ms) return {};
        verified=sum/count;
        return verified;
    }
    std::optional<float> worldY(float initialY) const {
        if (!verified) return {};
        const float y=*verified-initialY;
        if (!(std::abs(y)<=100.f)) return {}; // XFL1 wire limit
        return y;
    }
};
