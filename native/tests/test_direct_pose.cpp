#ifdef NDEBUG
#undef NDEBUG
#endif
#include "direct_pose.h"
#include "focus.h"
#include <cassert>
#include <cstdio>
#include <thread>

using namespace pvr;

static PublishedPose sample(uint64_t id) {
    return {{100+id, id, {.15f,-.27f,1.4f}, {0,.6f,0,.8f}, .063f},
            700+id, 500+id, 3};
}

static vr::HmdMatrix34_t matrix(const PublishedPose &p) {
    return EyeProjection{0,0,0,0,p.xyz[0],p.xyz[1],p.xyz[2],
                         p.xyzw[0],p.xyzw[1],p.xyzw[2],p.xyzw[3]}.eyeToHead();
}

static void conversion() {
    auto out = sample(12);
    const vr::HmdMatrix34_t yaw{{{0,0,1,2},{0,1,0,-3},{-1,0,0,4}}};
    assert(poseFromMatrix(yaw,out));
    assert(out.xyz[0]==2 && out.xyz[1]==-3 && out.xyz[2]==4);
    assert(std::abs(out.xyzw[1]*out.xyzw[3]-.5f)<1e-6f);
    assert(out.id==12 && out.tick==112 && out.ipd==.063f && out.epoch==3);
    for (int i=0; i<4; ++i) {
        auto p = sample(9);
        for (int j=0; j<4; ++j) p.xyzw[j]=i==j ? -1.f : 0.f;
        assert(poseFromMatrix(matrix(p),out));
        assert(std::abs(out.xyzw[i])==1);
    }
    auto p = sample(4);
    for (auto &q : p.xyzw) q=.5f;
    assert(poseFromMatrix(matrix(p),out));
    for (auto q : out.xyzw) assert(std::abs(q*out.xyzw[3]-.25f)<1e-6f);
    const auto before = out;
    for (auto value : {NAN, INFINITY, .001f}) {
        auto bad = yaw;
        bad.m[1][0] = value;
        assert(!poseFromMatrix(bad,out));
    }
    auto bad = yaw;
    bad.m[1][1] = -1;
    assert(!poseFromMatrix(bad,out));
    bad = yaw;
    bad.m[2][3] = NAN;
    assert(!poseFromMatrix(bad,out));
    assert(!poseFromMatrix({},out));
    assert(out.xyz[0]==before.xyz[0] && out.xyzw[1]==before.xyzw[1]);
}

static void matching() {
    DirectPoseHistory history;
    PublishedPose out = sample(99);
    auto p = sample(10);
    auto raw = matrix(p);
    assert(!history.match(raw,out) && out.id==99);
    history.push(p);
    auto q = p;
    q.xyzw[1]=0; q.xyzw[3]=1;
    ++q.publishedQpc;
    history.push(q); // same packet, resampled rotation
    assert(history.match(matrix(q),out) && out.publishedQpc==711);
    auto translated = sample(11);
    translated.xyz[0] += .001f;
    history.push(translated);
    assert(history.match(raw,out) && out.id==10 && out.publishedQpc==710);
    assert(history.match(matrix(translated),out) && out.id==11);
    q.xyz[0] += .001f;
    assert(!history.match(matrix(q),out)); // cannot combine two candidates
    raw.m[0][0] += 2e-7f;
    raw.m[1][3] += 3e-7f;
    assert(history.match(raw,out) && out.id==10);
    auto closePose = sample(12);
    closePose.xyz[1] += 5e-6f;
    history.push(closePose);
    assert(history.match(raw,out) && out.id==10);
    auto flipped = sample(13);
    for (auto &v : flipped.xyzw) v = -v;
    history.push(flipped);
    assert(history.match(raw,out) && out.id==13 && out.xyzw[1]==-.6f);
    assert(out.tick==113 && out.epoch==3 && out.ipd==.063f &&
           out.publishedQpc==713 && out.receivedQpc==513);
    for (int i=0; i<512; ++i) history.push(translated);
    assert(!history.match(raw,out) && out.id==13);
    ++p.epoch;
    history.push(p);
    assert(!history.match(matrix(translated),out));
    assert(history.match(raw,out) && out.epoch==4);
    history.clear();
    assert(!history.match(raw,out));
}

static void frameOrder() {
    DirectPoseOrder order;
    DirectPoseHistory history;
    auto game=sample(41);
    auto empty=sample(42);
    empty.xyz[0]+=.01f;
    history.push(game);
    history.push(empty);
    assert(!order.regresses(empty));
    order.enqueued(empty);

    // The first game submission matches a real but older publication.
    PublishedPose source{};
    assert(history.match(matrix(game),source) && source.id==41);
    assert(order.regresses(source) && source.id==41 && order.lastId()==42);
    assert(order.regresses(source)); // a drop cannot move the baseline back
    assert(!order.regresses(empty)); // repeated sample
    auto failed=sample(45);
    assert(!order.regresses(failed)); // simulated enqueue failure, no commit
    assert(!order.regresses(sample(43)) && order.lastId()==42);
    order.enqueued(sample(43));
    assert(order.regresses(empty));

    auto restart=sample(2);
    ++restart.epoch;
    assert(!order.regresses(restart));
    order.enqueued(restart);
    assert(!order.regresses(restart));
    --restart.id;
    assert(order.regresses(restart));
    order={}; // stop/start, including a reused epoch number
    assert(!order.regresses(restart));
}

static void gaze() {
    pvr1::Header h{};
    auto head=sample(3); // translated head, yaw already applied in world space
    StereoProjection optics{};
    for (int i=0;i<2;++i) {
        optics.eyes[i]={i?-1.f:-1.2f,i?1.2f:1.f,1.1f,-.9f,i?.032f:-.032f,0,0,0,0,0,1};
    }
    auto& g=h.gaze;
    g={2,UINT32_MAX-40,0x12345678,0x33};
    for (int i=0;i<4;++i) g[i+4]=std::bit_cast<uint32_t>(head.xyzw[i]);
    const auto forward=headGaze(h,head,49);
    assert(forward.ns && forward.tick==UINT32_MAX-40 && std::abs(forward.x)<1e-5f && std::abs(forward.y)<1e-5f &&
           std::abs(forward.z+1)<1e-5f);
    assert(!headGaze(h,head,50).ns);
    auto f=captureFocus(h,head,optics,49); // wraps, age 90
    assert(f.ns==0x3312345678ULL);
    assert(f.eye[0].x==1620 && f.eye[1].x==1260 && f.eye[0].y==1512 && f.eye[1].y==1512);
    auto centre=[](const Focus& v) {
        assert(!v.ns);
        for (const auto& crop:v.eye) assert(crop.x==1440 && crop.y==1332);
    };
    centre(captureFocus(h,head,optics,50));
    g[0]=3;
    centre(captureFocus(h,head,optics,49));
    g[0]=4;
    g[2]=g[3]=0;
    centre(captureFocus(h,head,optics,49));
    g[2]=1;
    g[6]=0x7fc00000;
    centre(captureFocus(h,head,optics,49));
    head.xyzw[1]=0; head.xyzw[3]=1;
    g[6]=0;
    g[5]=std::bit_cast<uint32_t>(.6f); g[7]=std::bit_cast<uint32_t>(.8f);
    const auto left=headGaze(h,head,49);
    assert(std::abs(left.x+.96f)<1e-5f && std::abs(left.z+.28f)<1e-5f);
    auto extreme=captureFocus(h,head,optics,49);
    assert(extreme.ns==1 && extreme.eye[0].x==0 && extreme.eye[1].x==0);
    g[5]=std::bit_cast<uint32_t>(-.6f);
    extreme=captureFocus(h,head,optics,49);
    assert(extreme.ns==1 && extreme.eye[0].x==2880 && extreme.eye[1].x==2880);
    g[5]=0;
    g[7]=std::bit_cast<uint32_t>(1.f);
    optics.eyes[1].y=-.1f;
    optics.eyes[1].w=std::sqrt(.99f);
    f=captureFocus(h,head,optics,49);
    assert(f.ns==1 && f.eye[0].x==1620 && f.eye[1].x<1260);
    assert(pvr1::default_video.valid() && !pvr1::default_video.dynamic());
    auto c=pvr1::default_video;
    c.video_width=3832;
    assert(!c.valid());
    c={960,888,720,336,750,250,5,0};
    assert(c.valid() && c.dynamic());
    c.preset=2;
    assert(!c.valid());
    c={3840,3552,7680,3552,1000,1000,3,0};
    assert(c.valid());
    c.input_flags=2;
    assert(!c.valid());
    c.input_flags=4;
    assert(!c.valid());
    c.input_flags=3;
    assert(c.valid() && c.eyeTracking() && c.openVrGaze() && !c.dynamic());
    c.outer_permille=0;
    assert(!c.valid());
    // Continuous densities, quantization and independent capping of the axes.
    static_assert(pvr1::VideoConfig{4800,4440,5040,2328,870,410,1,0}.valid());
    static_assert(pvr1::VideoConfig{7680,7104,7680,3552,1000,1000,5,0}.valid());
    static_assert(pvr1::VideoConfig{7680,7104,7680,3552,999,670,3,0}.valid());
    static_assert(pvr1::VideoConfig{7680,1776,7680,1776,1000,1000,1,0}.valid());
    static_assert(pvr1::VideoConfig{1920,7104,3840,3552,1000,1000,1,0}.valid());
    static_assert(!pvr1::VideoConfig{4800,4440,5040,2336,870,410,1,0}.valid());
    static_assert(!pvr1::VideoConfig{7688,7104,7680,3552,1000,1000,1,0}.valid());
    static_assert(!pvr1::VideoConfig{7680,7112,7680,3552,1000,1000,1,0}.valid());
    static_assert(!pvr1::VideoConfig{7680,7104,7680,3552,1000,671,1,0}.valid());
    static_assert(!pvr1::VideoConfig{7680,7104,7680,3552,749,670,1,0}.valid());
    static_assert(!pvr1::VideoConfig{7680,7104,7680,3552,1001,670,1,0}.valid());
}

int main() {
    gaze();
    conversion();
    matching();
    frameOrder();
    DirectPoseHistory history;
    auto raw = matrix(sample(1));
    std::thread writer([&] {
        for (int i=1; i<=4096; ++i) {
            if (i%256==0) history.clear();
            history.push(sample(i));
        }
    });
    PublishedPose out{};
    for (int i=0; i<4096; ++i) if (history.match(raw,out))
        assert(out.id && out.publishedQpc==700+out.id && out.receivedQpc==500+out.id);
    writer.join();
    assert(history.match(raw,out) && out.id==4096);
    puts("PASS projection, gaze expiry, video profile, direct pose conversion, history, frame order and concurrent publication");
}
