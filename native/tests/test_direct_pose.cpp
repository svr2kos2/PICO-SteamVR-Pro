#ifdef NDEBUG
#undef NDEBUG
#endif
#include "direct_pose.h"
#include "focus.h"
#include <cassert>
#include <cstdio>
#include <memory>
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

static void posePair() {
    // Use an exact 1,000 QPC ticks per refresh to isolate both strict limits.
    constexpr uint64_t frequency=90'000, now=5'000;
    auto raw=[](uint64_t id,uint64_t arrival) {
        return pvr1::Sample{sample(id).packet(),arrival};
    };
    PosePair pair{};
    assert(!pair.carry(10,now,frequency));
    pair.observe(raw(11,3001));
    assert(!pair.carry(10,now,frequency));
    pair.observe(raw(12,4001));
    assert(pair.carry(10,now,frequency));
    pair.observe(raw(12,4001)); // rereading the same publication keeps 11
    assert(pair.carry(10,now,frequency) && pair.older.pose.id==11);
    assert(!pair.carry(11,now,frequency)); // already carried
    assert(!pair.carry(10,now+3000,frequency)); // stalled producer

    auto eligible=[&](uint64_t older,uint64_t newest) {
        PosePair candidate{};
        candidate.observe(raw(11,older));
        candidate.observe(raw(12,newest));
        return candidate.carry(10,now,frequency);
    };
    assert(!eligible(3000,4500)); // older exactly two refreshes old
    assert(eligible(3001,4500));
    assert(!eligible(3500,4000)); // newest exactly one refresh old
    assert(eligible(3500,4001));
    assert(eligible(now,now));
    assert(!eligible(now,now+1));
    assert(!eligible(now,now-1)); // arrival clock regressed
    PosePair unstamped{};
    unstamped.observe(raw(11,0));
    unstamped.observe(raw(12,500));
    assert(!unstamped.carry(10,500,frequency)); // missing QPC, otherwise fresh

    pair.observe(raw(14,4500)); // lost 13 between consecutive reads
    assert(!pair.carry(11,now,frequency) && !pair.carry(12,now,frequency));
    assert(!pair.carry(10,now,frequency,true)); // pair must be adjacent
    pair.observe(raw(15,4600));
    assert(!pair.carry(12,now,frequency) && pair.carry(13,now,frequency));
    assert(pair.carry(12,now,frequency,true)); // N, N, N+2 catches up in phase
    assert(!pair.carry(11,now,frequency,true)); // larger gap
    assert(!pair.carry(12,5600,frequency,true)); // same age limits
    pair.observe(raw(1,4700)); // a restarted stream cannot inherit 15
    assert(!pair.older.pose.id && !pair.carry(13,now,frequency));
    pair.observe(raw(2,4800));
    assert(!pair.carry(0,now,frequency)); // no prior publication
    pair.observe(raw(3,4900));
    assert(pair.carry(1,now,frequency));

    auto layout=std::make_unique<pvr1::Layout>();
    layout->header.pose_words=std::bit_cast<std::array<uint32_t,12>>(sample(12).packet());
    auto setOlder=[&](uint64_t id) {
        layout->previous_pose_words=std::bit_cast<std::array<uint32_t,14>>(raw(id,3500));
    };
    pvr1::Sample prior{};
    setOlder(11);
    assert(pvr1::read_pose(*layout,&prior)->pose.id==12);
    assert(prior.pose.id==11 && prior.arrival_qpc==3500);
    setOlder(10);
    assert(pvr1::read_pose(*layout,&prior) && !prior.pose.id);
    setOlder(11);
    layout->header.pose_seq=3;
    assert(!pvr1::read_pose(*layout,&prior) && !prior.pose.id);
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

static void gazeHysteresis() {
    pvr1::Header h{};
    auto head=sample(1);
    head.xyzw[1]=0;
    head.xyzw[3]=1;
    StereoProjection optics{};
    for(auto& eye:optics.eyes) eye={-1,1,1,-1,0,0,0,0,0,0,1};
    auto& g=h.gaze;
    FocusHistory held{};
    uint32_t now=UINT32_MAX-20;
    for(auto size:aadt_profile::sizes) {
        const auto tier=aadt_profile::profile(size);
        const auto lo=tier.snap(.5f),hi=lo+tier.step;
        auto at=[&](float cell,float margin,uint64_t epoch=1) {
            const float u=(float(lo-tier.bias)+cell*tier.step)/size;
            const float angle=-.5f*std::atan(2*u-1);
            g[5]=std::bit_cast<uint32_t>(std::sin(angle));
            g[7]=std::bit_cast<uint32_t>(std::cos(angle));
            g[1]=++now;
            ++g[2];
            const auto raw=headGaze(h,head,now);
            const auto f=captureFocus(h,head,optics,now,false,tier,&held,margin,epoch);
            assert(f.ns==g[2] && raw.ns==f.ns);
            assert(headGaze(h,head,now).x==raw.x);
            for(const auto& c:f.eye)
                assert(c.validAadt(tier) && c.y==tier.snap(.5f) && c.x==f.eye[0].x);
            return f.eye[0].x;
        };
        for(float margin:{0.f,.25f,.5f}) {
            auto last=at(.4f,margin);
            unsigned changes=0;
            for(int i=0;i<120;++i) {
                const auto next=at(i%2?.4f:.6f,margin);
                changes+=last!=next;
                last=next;
            }
            assert(changes==(margin>0 ? 0u : 120u));
            assert(at(.51f+margin,margin)==hi);
            assert(at(.49f-margin,margin)==lo);
            assert(at(6.f,margin)==lo+6*tier.step); // saccade, no intermediate steps
            assert(at(-500.f,margin)==tier.first);
            assert(at(500.f,margin)==tier.last);
        }
        assert(at(.4f,.25f)==lo && at(.6f,.25f)==lo);
        assert(at(.6f,.5f)==hi); // live setting changed
        assert(at(.4f,.5f,2)==lo);
        assert(at(.6f,.5f,2)==lo);
        now+=100;
        assert(at(.6f,.5f,2)==hi); // no intervening Present during tracking gap
        g[2]=1;
        assert(at(.4f,.5f,2)==lo); // clock reset
        g[2]=0;
        assert(!captureFocus(h,head,optics,now,false,tier,&held,.5f,2).ns);
        assert(at(.6f,.5f,2)==hi);
        assert(at(.4f,0)==lo && at(.6f,.25f)==hi);
    }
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
    // A stale or absent narrow-layout ray must use head-forward, even if
    // the head is currently yawed in world space. It is not a gaze sample.
    for (int i=0;i<2;++i) {
        const float a=i?-.08726646f:.08726646f;
        optics.eyes[i]={-1.0912549f,1.0912549f,.9324737f,-.9324737f,i?.032f:-.032f,
                        0,0,0,sinf(a/2),0,cosf(a/2)};
    }
    auto forwardCrop=[](const Focus& v,uint64_t ns) {
        assert(v.ns==ns && v.eye[0].x==1584 && v.eye[1].x==1296);
        for (const auto& crop:v.eye) assert(crop.y==1332 && crop.valid());
    };
    constexpr auto tier=aadt_profile::profile(5184);
    auto forwardAadt=[&](const Focus& v,uint64_t ns) {
        assert(v.ns==ns && v.eye[0].x==2802 && v.eye[1].x==2377);
        for (const auto& crop:v.eye) assert(crop.y==2602 && crop.validAadt(tier));
    };
    forwardCrop(captureFocus(h,head,optics,49,true),1);
    forwardAadt(captureFocus(h,head,optics,49,false,tier),1);
    head=sample(3);
    forwardCrop(captureFocus(h,head,optics,50,true),0);
    forwardAadt(captureFocus(h,head,optics,50,false,tier),0);
    centre(captureFocus(h,head,optics,50));
    g[0]=5;
    forwardCrop(captureFocus(h,head,optics,49,true),0);
    g[0]=6;
    g[2]=0;
    forwardCrop(captureFocus(h,head,optics,49,true),0);
    g[2]=123;
    const auto right=captureFocus(h,head,optics,49,true);
    assert(right.ns==123 && right.eye[0].x==2880 && right.eye[1].x==2880);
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
    constexpr pvr1::VideoConfig narrow{7680,7104,4448,2056,1000,250,1,7};
    static_assert(narrow.valid() && narrow.narrow() && narrow.dynamic()
                  && narrow.eyeTracking() && narrow.openVrGaze());
    constexpr pvr1::VideoConfig ordinary{5088,4704,4448,2056,1000,250,1,3};
    static_assert(ordinary.valid() && !ordinary.narrow());
    static_assert(!pvr1::VideoConfig{5088,4704,4448,2056,1000,250,1,7}.valid());
    static_assert(!pvr1::VideoConfig{7680,7104,6720,3112,1000,250,1,7}.valid());
    static_assert(!pvr1::VideoConfig{7680,7104,4448,2056,1000,251,1,7}.valid());
    static_assert(!pvr1::VideoConfig{7680,7104,4448,2056,999,250,1,7}.valid());
    c=narrow;
    for (uint32_t preset:{1u,2u,3u,4u,5u}) {
        c.preset=preset;
        assert(c.valid()==bool(preset%2));
    }
    for (uint32_t flags=0;flags<16;++flags) {
        c.input_flags=flags;
        assert(c.valid()==(flags==7));
    }
}

static void aadtModel() {
    constexpr pvr1::VideoConfig pair{5184,5184,2176,3136,1000,400,1,11};
    static_assert(pair.valid() && pair.aadt() && pair.avc() && !pair.narrow() && pair.dynamic());
    static_assert(pvr1::VideoConfig{5184,5184,2176,2176,1000,400,1,11}.valid());
    static_assert(!pvr1::VideoConfig{5184,5184,2176,2160,1000,400,1,11}.valid());
    static_assert(!pvr1::VideoConfig{5184,5184,4352,3136,1000,400,1,11}.valid());
    for (uint32_t flags=0;flags<64;++flags) {
        auto c=pair;
        c.input_flags=flags;
        for (uint32_t preset=0;preset<7;++preset) {
            c.preset=preset;
            assert(c.valid()==((flags==11 || flags==27 || flags==43 || flags==59) && (preset==1 || preset==3 || preset==5)));
            if (c.valid()) assert(c.avc()==(flags==11));
        }
    }
    pvr1::VideoControl request{};
    request.render_size=1920;
    request.mbps=600;
    request.preset=5;
    request.codec=1;
    auto hevc=request.requested(pair);
    assert(hevc && !hevc->avc() && hevc->preset==5 && hevc->input_flags==27);
    assert(!request.requested(pvr1::default_video));
    request.preset=0;
    assert(!request.requested(pair)); // preset zero requires both extension words zero
    request.codec=0;
    request.render_size=3120;
    auto legacy=request.requested(*hevc);
    assert(legacy && !legacy->avc() && legacy->preset==5 && legacy->render_width==3120);
    request.preset=3;
    auto avc=request.requested(*legacy);
    assert(avc && avc->avc() && avc->preset==3 && avc->input_flags==11);
    request.codec=2;
    auto av1=request.requested(*hevc);
    assert(av1 && av1->av1() && !av1->avc() && av1->input_flags==43);
    request.codec=3;
    assert(request.requested(pair)->tenBit() && !request.requested(pair)->av1());
    request.codec=4;
    assert(request.requested(pair)->tenBit() && request.requested(pair)->av1());
    request.codec=5;
    auto planar=request.requested(pair);
    assert(planar && planar->planar() && planar->video_width==4032 && planar->video_height==2048);
    for (unsigned id : {6u,7u,8u}) {
        request.codec=id;
        auto v=request.requested(pair);
        assert(v && v->planar() && v->tenBit()==(id==8) && v->av1()==(id!=6));
    }
    request.codec=9;
    assert(!request.requested(pair));
    request.render_size=3480;
    assert(!request.requested(pair));
    request.codec=6;
    assert(!request.requested(pair));
    static_assert(aadt::nodes==31 && std::tuple_size_v<decltype(aadt::triangles())> == 5400);
    static_assert(!pvr1::VideoConfig{2048,2048,1024,1664,1000,600,1,11}.valid());
    // Reference results for both canvas types and all quantized centres.
    struct Expected { unsigned render,color,width,height,first,center,last; float span; };
    constexpr Expected cases[]{
        {1728, 864, 896,1408, 504, 869,1224,378},
        {1920, 960, 960,1536, 560, 960,1360,480},
        {2208,1104,1152,1728, 644,1109,1564,483},
        {2592,1296,1344,1984, 756,1296,1836,648},
        {3120,1300,1344,2048, 925,1550,2200,682.5f},
        {3480,1450,1472,2240,1025,1750,2450,761.25f},
        {4320,1800,1856,2688,1275,2150,3050,945},
        {5184,2160,2176,3136,1527,2602,3652,1134},
    };
    int counts[8]{};
    for (auto [r,color,w,h,first,mid,last,span]:cases) {
        const bool small=r<3000;
        pvr1::VideoConfig c{r,r,w,h,1000,small?600u:400u,1,11};
        const auto t=c.tier();
        assert(c.valid() && t.color==color && t.step==(small?5u:25u));
        assert(t.snap(0)==first && t.snap(.5f)==mid && t.snap(1)==last);
        assert(!t.validFocus(first-1) && !t.validFocus(last+1) && !t.validFocus(mid+1));
        c.video_height=w;
        assert(c.valid());
        c.video_height=h+64;
        assert(!c.valid());
        c.video_height=h;
        c.outer_permille=small?400:600;
        assert(!c.valid());
        for (unsigned center=first;center<=last;center+=t.step) {
            assert(t.validFocus(center) && t.snap((center-t.bias)/float(r))==center);
            assert(aadt::pixel(t,0,center)==0 && aadt::pixel(t,30,center)==color);
            // The dense interval shifts by a whole number of colour pixels.
            const float shift=small ? -int(r+8*center)/20.f : (int(r)-72*int(center))/120.f;
            assert(shift==std::round(shift));
            float full=0;
            for (int i=0;i<30;++i) {
                const auto x=aadt::pixel(t,i,center),dx=aadt::pixel(t,i+1,center)-x;
                const float width=r/32.f*(aadt::index(i+1)-aadt::index(i));
                assert(dx>0 && dx<=width);
                if (dx==width) {
                    assert(x==r/32.f*aadt::index(i)+shift);
                    full+=width;
                }
            }
            assert(full>0 && (center!=mid || full==span));
            if (r==5184) {
                assert(full>=810 && full<=1134);
                ++counts[int(full/162)];
            }
        }
    }
    assert(counts[5]==8 && counts[6]==13 && counts[7]==65);
}

int main() {
    gaze();
    gazeHysteresis();
    aadtModel();
    conversion();
    matching();
    posePair();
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
