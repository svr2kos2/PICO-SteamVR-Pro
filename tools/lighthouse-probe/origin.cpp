// Diagnostic view of the same reference used for anchor creation.
#include "origin_probe.h"
#include <charconv>
#include <iomanip>
#include <iostream>

using namespace vr;
using namespace psvrp::alignment;

int main(int argc,char** argv) try {
    const bool baseline=argc==4 && std::string_view(argv[3])=="--baseline";
    if ((argc!=3 && !baseline) || std::string_view(argv[1])!="--pid") return 1;
    uint32_t pid{};
    auto end=argv[2]+std::char_traits<char>::length(argv[2]);
    auto parsed=std::from_chars(argv[2],end,pid);
    if (parsed.ec!=std::errc{} || parsed.ptr!=end || !pid) return 1;
    Reader reader;
    if (!reader.open(pid)) throw std::runtime_error("no active PSVRP diagnostic session");
    EVRInitError err{};
    auto* system=VR_Init(&err,VRApplication_Background);
    if (!system || err!=VRInitError_None) throw std::runtime_error("cannot connect to SteamVR");
    struct Shutdown { ~Shutdown(){VR_Shutdown();} } shutdown;
    if (property(*system,0,Prop_SerialNumber_String)!="PSVRP-PRO-HMD-1" || !reader.connected())
        throw std::runtime_error("not the managed session");
    const Matrix result=captureOrigin(*system,reader,pid,baseline,&std::cout);
    std::cout<<"P_from_L"<<std::setprecision(12);
    for (auto& row:result) for (double v:row) std::cout<<" "<<v;
    std::cout<<"\n";
    return 0;
} catch (const std::exception& e) {
    std::cerr<<"Origin probe: "<<e.what()<<"\n";
    return 2;
}
