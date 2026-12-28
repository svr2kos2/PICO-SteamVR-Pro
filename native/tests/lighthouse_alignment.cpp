#include "../lighthouse-proxy/alignment.h"
#include "reference_scene.hpp"
#include <cstdio>
#include <limits>
#include <utility>

namespace {
using namespace psvrp::alignment;
constexpr Matrix offset{{{0,1,0,-1.25},{-1,0,0,.25},{0,0,1,.375}}};
constexpr Matrix standingHead{{{0,0,1,.875},{0,1,0,1.375},{-1,0,0,-2.25}}};

void expect(const Matrix& actual,const Matrix& wanted) {
    requireRigid(actual);
    if (!closePose(actual,wanted,1e-10,1e-8)) throw std::runtime_error("unexpected transform");
}

void reject(const char* why,auto action) {
    try { action(); }
    catch (const std::runtime_error&) { return; }
    throw std::runtime_error(why);
}

Frame sample() {
    Frame f{reference::standing_from_raw,identity,{}};
    f.head[0][3]=.25; f.head[1][3]=1.5; f.head[2][3]=-.375;
    // Driver world, device and head each rotate about a different axis.
    const double s=std::sqrt(.5);
    const double world[]{.5,-.25,.125,s,0,0,s},head[]{.125,0,.25,s,0,-s,0};
    for (int i=0;i<2;++i) {
        const double body[]{1+.5*i,.5,-.25,s,s,0,0};
        const auto up=compose(fromPose(world),compose(fromPose(body),fromPose(head)));
        expect(up,Matrix{{{1,0,0,.25},{0,0,-1,.875+.5*i},{0,1,0,-.125}}});
        // Independent SteamVR observations, including the user's Standing transform.
        const Matrix standing{{{0,1,0,1.5},{-1,0,0,-.125},{0,0,1,-1.625-.5*i}}};
        f.devices.push_back({i ? "INDEX" : "TRACKER",up,compose(inverse(f.standingFromPico),standing)});
    }
    f.validate(standingHead);
    return f;
}

void observations() {
    const auto on=sample();
    for (const auto& device:on.devices) expect(delta(device),offset);
    auto reordered=on;
    std::swap(reordered.devices[0],reordered.devices[1]);
    on.checkStatic(reordered);
    auto change=[&](const char* why,auto edit) {
        auto f=on;
        edit(f);
        reject(why,[&]{ f.validateInputs(); on.checkStatic(f); });
    };
    change("reference changed",[](Frame& f){ f.standingFromPico[1][3]+=.01; });
    change("HMD moved",[](Frame& f){ f.head[0][3]+=.03; });
    auto turned=on;
    turned.head=compose(offset,turned.head);
    turned.validate(compose(turned.standingFromPico,turned.head));
    on.checkStatic(turned,HeadMotion::Tracked);
    reject("wrong HMD pose despite tracked head motion",[&]{ turned.validate(standingHead); });
    turned.standingFromPico[1][3]+=.01;
    reject("Standing drift despite tracked head motion",[&]{ on.checkStatic(turned,HeadMotion::Tracked); });
    change("device substitution",[](Frame& f){ f.devices[0].serial="OTHER"; });
    change("device removed",[](Frame& f){ f.devices.pop_back(); });
    change("duplicate serial",[](Frame& f){ f.devices[1].serial="TRACKER"; });
    change("invalid matrix",[](Frame& f){ f.devices[1].upstream[0][0]=1.02; });
    change("one-sided change",[](Frame& f){ f.devices[0].effective[0][3]+=.02; });
    change("moving controller",[](Frame& f){
        f.devices[1].upstream[2][3]+=.02;
        f.devices[1].effective[2][3]+=.02;
    });
    reject("Standing baked into HMD",[&]{ on.validate(on.head); });
}

void virtualOrigin() {
    auto step=identity;
    step[0][3]=.5;
    const auto shifted=compose(offset,step);
    validateOrigin(offset,shifted,offset,false);
    validateOrigin(identity,step,identity,true);
    reject("missing offset",[&]{ validateOrigin(identity,step,identity,false); });
    reject("offset on baseline",[&]{ validateOrigin(offset,shifted,offset,true); });
    reject("global instead of local axis",[&]{ validateOrigin(offset,compose(step,offset),offset,false); });
    reject("stale pose",[&]{ validateOrigin(offset,offset,offset,false); });
    reject("origin changed",[&]{ validateOrigin(offset,shifted,identity,false); });
    step[0][3]=.55;
    reject("scaled positions",[&]{ validateOrigin(offset,compose(offset,step),offset,false); });
}
} // namespace

int main() try {
    observations();
    virtualOrigin();
    auto bad=identity;
    bad[2][2]=-1;
    reject("reflection",[&]{ requireRigid(bad); });
    bad=identity;
    bad[1][3]=std::numeric_limits<double>::infinity();
    reject("non-finite position",[&]{ requireRigid(bad); });
    const double zero[7]{};
    reject("zero quaternion",[&]{ fromPose(zero); });
    std::puts("PASS Lighthouse alignment: virtual origin, rigid transforms and physical readback");
    return 0;
} catch (const std::exception& error) {
    std::fprintf(stderr,"Lighthouse alignment test: %s\n",error.what());
    return 1;
}
