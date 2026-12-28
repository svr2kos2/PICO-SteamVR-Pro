// Read-only comparison in one running PSVRP session. No driver requests,
// chaperone writes, calibration profiles, or reliance on a base station pose.
#include "observer.h"
#include <charconv>
#include <cstring>
#include <iostream>
#include <string_view>

namespace {
using namespace vr;
using namespace psvrp::alignment;

Frame capture(Observer& observer) {
    auto middle=observer.capture();
    std::cout<<"HMD and Standing stable. Physical devices: "<<middle.devices.size()<<"\n";
    for (const auto& device:middle.devices) {
        const auto offset=delta(device);
        std::cout<<"  world offset "<<1000*metres(offset,identity)<<" mm, "
                 <<degrees(offset,identity)<<" deg\n";
    }
    return middle;
}

} // namespace

int main(int argc,char** argv) try {
    uint32_t pid=0;
    if (argc==3 && std::string_view(argv[1])=="--pid") {
        const auto end=argv[2]+std::strlen(argv[2]);
        const auto parsed=std::from_chars(argv[2],end,pid);
        if (parsed.ec!=std::errc{} || parsed.ptr!=end) pid=0;
    }
    if (!pid) throw std::runtime_error("Usage: alignment-probe.exe --pid <vrserver PID>");
    EVRInitError err{};
    auto* system=VR_Init(&err,VRApplication_Background);
    if (!system || err!=VRInitError_None) throw std::runtime_error(VR_GetVRInitErrorAsEnglishDescription(err));
    struct Shutdown { ~Shutdown() { VR_Shutdown(); } } shutdown;
    Observer observer(*system,pid);
    if (capture(observer).devices.empty()) throw std::runtime_error("no physical device to compare");
    return 0;
} catch (const std::exception& error) {
    std::cerr<<"Alignment probe: "<<error.what()<<". Nothing was saved or applied.\n";
    return 1;
}
