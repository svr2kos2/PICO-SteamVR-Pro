#pragma once
#include <openxr/openxr.h>
#include <cmath>

// Exercise application-owned projection in all three graphics probes.
// Each centre marker moves beyond the original marker in the opposite
// direction from the other eye. verify.cpp checks decoded pixels there.
inline void resizeProbeInsets(XrView (&views)[4]) {
    for(int e=0;e<2;++e) {
        auto& f=views[e+2].fov;
        const auto left=std::tan(f.angleLeft),top=std::tan(f.angleUp);
        const auto w=std::tan(f.angleRight)-left,h=std::tan(f.angleDown)-top;
        const float x=e ? .01f : .19f;
        f={std::atan(left+x*w),std::atan(left+(x+.8f)*w),
           std::atan(top+.1f*h),std::atan(top+.9f*h)};
    }
}
