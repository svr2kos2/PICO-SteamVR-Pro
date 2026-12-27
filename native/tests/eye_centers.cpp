// Read-only observer for a running PSVRP session. No scene, compositor or GPU.
#include "scene_session.h"
#include "vrs_gaze.h"
#include <array>
#include <thread>

namespace {
using namespace scene_test;
using Pair=std::array<HmdVector2_t,2>;

bool finite(const Pair& p) {
    for (auto& eye:p) for (float f:eye.v) if (!std::isfinite(f)) return false;
    return true;
}

// Classify the binocular mean to avoid treating asymmetric frusta as motion.
// Keep a dead zone so that centered and ambiguous samples don't inflate matches.
enum Direction { Left,Right,Up,Down,Center };
Direction direction(const Pair& p) {
    float x=.5f*(p[0].v[0]+p[1].v[0]),y=.5f*(p[0].v[1]+p[1].v[1]);
    if (std::max(std::abs(x),std::abs(y))<.16f) return Center;
    if (std::abs(x)>std::abs(y)) return x<0?Left:Right;
    return y>0?Up:Down;
}

struct Gap {
    unsigned count=0;
    double sum=0;
    float peak=0;
    void add(const Pair& a,const Pair& b) {
        // Worst coordinate difference over both eyes per paired poll, in NDC.
        float delta=0;
        for (int i=0;i<2;++i) for (int j=0;j<2;++j)
            delta=std::max(delta,std::abs(a[i].v[j]-b[i].v[j]));
        sum+=delta;
        peak=std::max(peak,delta);
        ++count;
    }
    void print(const char* label) const {
        std::printf(" %s_pairs=%u",label,count);
        if (count) std::printf(" %s_gap_mean_max=%.4f/%.4f",label,sum/count,peak);
    }
};

struct Stats {
    unsigned valid=0,invalid=0,refValid=0,projValid=0,outside=0,refLostCentered=0;
    unsigned dirs[5]{},agree=0,compared=0;
    Pair low{},high{};
    Gap atlas,projection;
    void add(bool ok,const Pair& ndc,bool projOk,const Pair& proj,const vrs::Gaze& ref) {
        refValid+=ref.valid;
        projValid+=projOk;
        if (!ok) { ++invalid; return; }
        if (!valid) low=high=ndc;
        bool beyond=false;
        for (int i=0;i<2;++i) for (int j=0;j<2;++j) {
            float f=ndc[i].v[j];
            low[i].v[j]=std::min(low[i].v[j],f);
            high[i].v[j]=std::max(high[i].v[j],f);
            beyond|=std::abs(f)>1;
        }
        ++valid;
        outside+=beyond;
        const auto dir=direction(ndc);
        ++dirs[dir];
        if (projOk) projection.add(ndc,proj);
        if (!ref.valid) {
            refLostCentered+=dir==Center;
            return;
        }
        // The Atlas stores a quantized, edge-clamped top-left corner in Y-down UV.
        // OpenVR may return a newer or older sample. Neither gap is a latency.
        Pair expected{};
        for (int i=0;i<2;++i) {
            expected[i].v[0]=2*(ref.eye[i].x+.125f)-1;
            expected[i].v[1]=1-2*(ref.eye[i].y+.125f);
        }
        atlas.add(ndc,expected);
        const auto want=direction(expected);
        if (want!=Center) { ++compared; agree+=dir==want; }
    }
    void print(const char* label) const {
        std::printf("%s valid=%u invalid=%u outside=%u L/R/U/D/C=%u/%u/%u/%u/%u "
                    "ref_valid=%u directional_agreement=%u/%u proj_valid=%u",
                    label,valid,invalid,outside,dirs[Left],dirs[Right],dirs[Up],dirs[Down],
                    dirs[Center],refValid,agree,compared,projValid);
        atlas.print("ref");
        std::printf(" ref_lost_centered=%u",refLostCentered);
        projection.print("proj");
        if (valid) for (int i=0;i<2;++i)
            std::printf(" %c_xy=[%.3f,%.3f]/[%.3f,%.3f]",i?'R':'L',
                        low[i].v[0],high[i].v[0],low[i].v[1],high[i].v[1]);
        std::puts("");
        std::fflush(stdout);
    }
};

int probe(int seconds) {
    const DWORD pid=serverId();
    auto process=server(pid);
    Session session(VRApplication_Background);
    session.verify();
    vrs::GazeReader reader(pid);
    auto* system=session.system;
    HmdMatrix44_t projection[2]{};
    for (auto i:{Eye_Left,Eye_Right}) {
        projection[i]=system->GetProjectionMatrix(i,.1f,100.f);
        float l,r,t,b;
        system->GetProjectionRaw(i,&l,&r,&t,&b);
        auto& m=projection[i].m;
        std::printf("eye=%d raw=%.4f/%.4f/%.4f/%.4f scale=%.4f/%.4f offset=%.4f/%.4f\n",
                    int(i),l,r,t,b,m[0][0],m[1][1],m[0][2],m[1][2]);
    }
    Stats total,interval;
    const auto start=Clock::now(),end=start+std::chrono::seconds(seconds);
    auto next=start+std::chrono::seconds(1);
    while (Clock::now()<end) {
        require(WaitForSingleObject(process.get(),0)==WAIT_TIMEOUT,"PSVRP server exited");
        VREvent_t event{};
        while (system->PollNextEvent(&event,sizeof(event))) {
            if (event.eventType==VREvent_Quit) {
                system->AcknowledgeQuit_Exiting();
                total.print("interrupted");
                return 2;
            }
        }
        Pair ndc{},proj{};
        auto ref=reader.read();
        bool ok=system->GetEyeTrackedFoveationCenter(&ndc[0],&ndc[1]) && finite(ndc);
        bool projOk=true;
        for (int i=0;i<2;++i)
            projOk&=system->GetEyeTrackedFoveationCenterForProjection(&projection[i],&proj[i]);
        for (auto* stats:{&interval,&total}) stats->add(ok,ndc,projOk && finite(proj),proj,ref);
        if (Clock::now()>=next) {
            interval.print("interval");
            interval={};
            next+=std::chrono::seconds(1);
        }
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    }
    total.print("total");
    return total.valid ? 0 : 2;
}
} // namespace

int main(int argc,char** argv) try {
    constexpr auto usage="Usage: eye_centers.exe --seconds 1..120 (active PSVRP session)";
    require(argc==3 && !std::strcmp(argv[1],"--seconds"),usage);
    int seconds{};
    const auto end=argv[2]+std::strlen(argv[2]);
    const auto parsed=std::from_chars(argv[2],end,seconds);
    require(parsed.ec==std::errc{} && parsed.ptr==end && seconds>=1 && seconds<=120,usage);
    return probe(seconds);
} catch (const std::exception& e) {
    std::fprintf(stderr,"eye_centers: %s\n",e.what());
    return 1;
}
