#include "dashboard.hpp"
#include <cstdio>
#include <cstdlib>

using namespace psvrp;
#define CHECK(c) do { if (!(c)) { std::fprintf(stderr,"failed: %s (%d)\n",#c,__LINE__); std::exit(1); } } while (false)

struct Scene {
    hands::Snapshot s{};
    Dashboard dashboard;
    uint64_t ms=1000;
    Scene() {
        s.rotation[3]=1;
        s.flags=hands::head_valid|hands::gaze_valid;
        s.gaze_in_head[2]=-1;
        s.hands[1].valid=0x3ffffff;
    }
    DashboardInput tick(uint32_t request=0, float x=0) {
        ms+=12;
        s.sample_ns=ms*1'000'000;
        auto& h=s.hands[1];
        h.joints[5].x=x-.005f;
        h.joints[10].x=x+.005f;
        return dashboard.update(&s,ms,request);
    }
    void arm() { for (int i=0;i<6;++i) CHECK(!tick().click); }
};

void lock() {
    Scene r;
    r.arm();
    auto start=r.tick(routes::Lock);
    CHECK(start.locked && !start.click);
    r.s.gaze_in_head[0]=.6f;
    r.s.gaze_in_head[2]=-.8f;
    for (int i=0;i<10;++i) {
        auto out=r.tick(routes::Lock|routes::Index,.04f);
        CHECK(!out.click && out.locked && out.x==0);
    }
    r.s.position[0]=.1f;
    auto locked=r.tick(routes::Lock);
    CHECK(!locked.click && locked.locked && locked.x<0);
    auto released=r.tick(routes::Index);
    CHECK(!released.locked && !released.click);
    for (int i=0;i<10;++i) CHECK(!r.tick(routes::Index).click);
    r.arm();
    CHECK(r.tick(routes::Index).click);
    CHECK(!r.tick(routes::Index|routes::Lock).locked);
    CHECK(!r.tick(routes::Lock).locked);
    r.arm();
    auto tie=r.tick(routes::Index|routes::Lock);
    CHECK(!tie.click && !tie.locked);
}

void loss(uint32_t request) {
    for (int mode=0;mode<8;++mode) {
        Scene r;
        r.arm();
        auto start=r.tick(request);
        CHECK(start.locked || start.click);
        if (mode==0) r.dashboard.visibilityChanged(false);
        if (mode==1) r.s.hands[1].valid=0;
        if (mode==2) r.ms+=100;
        if (mode==3) r.dashboard.update(nullptr,r.ms+1,0);
        if (mode==4) {
            // A stalled sample expires even if the last route was held.
            auto stale=r.dashboard.update(&r.s,r.ms+96,request);
            CHECK(!stale.locked && !stale.click);
            r.ms+=96;
        }
        if (mode==5) {
            r.s.flags=hands::head_valid;
            auto expired=r.dashboard.update(&r.s,r.ms+1,request);
            CHECK(!expired.valid && !expired.locked && !expired.click && !expired.claim);
        }
        if (mode==6) r.s.gaze_in_head[2]=0;
        if (mode==7) r.s.rotation[3]=0;
        auto off=r.tick(request);
        if (mode<2 || mode>4) CHECK(!off.valid && !off.claim);
        CHECK(!off.locked && !off.click);
        if (mode==0) r.dashboard.visibilityChanged(true);
        r.s.hands[1].valid=0x3ffffff;
        r.s.flags=hands::head_valid|hands::gaze_valid;
        r.s.gaze_in_head[2]=-1;
        r.s.rotation[3]=1;
        off=r.tick(request);
        CHECK(!off.locked && !off.click);
        r.arm();
        auto resumed=r.tick(request);
        CHECK(resumed.locked || resumed.click);
    }
}

void coldStart() {
    Scene r;
    CHECK(r.tick().claim);
    CHECK(r.tick(routes::Index).click);
    for (int i=0;i<50;++i) r.tick();
    CHECK(!r.tick().claim);
    bool delayed=false;
    for (int i=0;i<90;++i) delayed|=r.tick().claim;
    CHECK(delayed);
    for (int i=0;i<800;++i) r.tick();
    for (int i=0;i<100;++i) CHECK(!r.tick().claim);
    // The compositor started late and only now reports activation.
    r.dashboard.visibilityChanged(true);
    CHECK(r.tick().claim);
    CHECK(r.tick(routes::Index).click);
    r.dashboard.visibilityChanged(false);
    CHECK(!r.tick(routes::Index).click);
    CHECK(!r.tick().claim);
    r.dashboard.visibilityChanged(true);
    auto held=r.tick(routes::Index);
    CHECK(held.claim && !held.click);
    r.arm();
    CHECK(r.tick(routes::Index).click);
    // Close and reopen between polls while still holding the pinch.
    r.dashboard.visibilityChanged(false);
    r.dashboard.visibilityChanged(true);
    CHECK(!r.tick(routes::Index).click);
}

int main() {
    coldStart();
    lock();
    loss(routes::Index);
    loss(routes::Lock);
    Scene r;
    CHECK(!r.tick(routes::Index).click);
    r.arm();
    CHECK(r.tick(routes::Index).click);
    r.s.gaze_in_head[0]=-.4f;
    r.s.gaze_in_head[2]=-.9165f;
    auto drag=r.tick(routes::Index,.05f);
    CHECK(drag.click && drag.x>.05f);
    r.s.position[0]=.25f;
    CHECK(r.tick(routes::Index,.05f).x<0);
    CHECK(!r.tick().click);
    r.arm();
    CHECK(r.tick(routes::Index).click);
    r.s.hands[1].valid&=~(1u<<10);
    auto lost=r.tick(routes::Index);
    CHECK(!lost.click && lost.x<-.35f);
    r.s.hands[1].valid=0x3ffffff;
    CHECK(!r.tick(routes::Index).click);
    r.arm();
    r.s.flags=hands::head_valid;
    CHECK(!r.tick(routes::Index).click);
    std::puts("Dashboard capture, gaze, drag, lock, release and tracking loss passed");
}
