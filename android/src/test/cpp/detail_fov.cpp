// Run with test.ps1 on Windows, or compile as C++20 with OpenXR headers.
#include "../../../cpp/geometry.hpp"
#include "../../../cpp/eye_size.hpp"
#include "../../../cpp/pacing.hpp"
#include "../../../cpp/stereo_pairs.hpp"
#include "../../../cpp/hand_sample.hpp"
#include <cassert>
#include <cstring>
#include <limits>
#include <memory>

namespace {
void opaqueCoverage() {
    // Exhaustively compare the fast eligibility guard with the regular shader
    // inputs for every VID4 canvas, current mix and optional mask combination.
    for (auto size:aadt_profile::sizes) for (bool square:{false,true}) {
        const auto t=aadt_profile::profile(size);
        VideoLayout v{int(t.width),int(square?t.width:t.height),int(size),int(size),1.f,.4f,false,true};
        for (unsigned bits=0;bits<512;++bits) {
            Meta frame{};
            frame.opaqueRequested=bits&1 ? 1.f : 0.f;
            frame.opacity=bits&2 ? .5f : 1.f;
            frame.peripheralVrs=bits&4 ? 1.f : 0.f;
            const bool mask=bits&8;
            VideoMix mix{bits&16 ? .5f : 0.f,bits&32 ? .95f : 1.f,
                         bool(bits&64),bool(bits&128),bool(bits&256)};
            Push p{};
            p.settings={0.f,0.f,frame.opacity,mask?1.f:0.f};
            mix.apply(p);
            const bool readsCoverage=p.settings.w==1.f || (!square && p.settings.w!=3.f);
            const bool expected=frame.opaqueRequested==1.f && !mix.arms &&
                                !readsCoverage && p.settings.x==1.f && p.settings.z==1.f;
            assert(mix.canUseOpaque(frame,v,mask)==expected);
            v.legend=false;
            assert(!mix.canUseOpaque(frame,v,mask));
            v.legend=true;
        }
    }
}

void handSamples() {
    constexpr auto flags=XR_SPACE_LOCATION_POSITION_VALID_BIT|XR_SPACE_LOCATION_ORIENTATION_VALID_BIT;
    XrHandJointLocationEXT joints[XR_HAND_JOINT_COUNT_EXT]{};
    for (auto& j:joints) {
        j.locationFlags=flags;
        j.pose={{0,0,0,.999f},{.1f,1.5f,-.25f}};
    }
    HandSample frame;
    joints[10].pose.position.x=.11f;
    frame.set(0,joints,NAN);
    assert(frame.mask[0]==0x3ffffff && frame.mask[1]==0);
    assert(frame.data[0]==1 && frame.data[1]==.1f && frame.data[2]==1.5f && frame.data[3]==-.25f);
    assert(std::abs(frame.data[7]-1)<1e-6f);
    HandSample menu;
    menu.set(0,joints,0.f);
    assert(menu.mask[0]==frame.mask[0] && menu.data[0]==0.f);
    assert(std::equal(menu.data.begin()+1,menu.data.end(),frame.data.begin()+1));
    joints[10].pose.position.x=.20f;
    frame.set(1,joints,.8f);
    assert(frame.mask[1]==0x3ffffff && frame.data[HandSample::stride]==.8f);
    HandSample partial;
    partial.set(0,joints,NAN);
    assert(partial.data[0]==0);
    joints[0].locationFlags=XR_SPACE_LOCATION_ORIENTATION_VALID_BIT;
    joints[1].locationFlags=XR_SPACE_LOCATION_POSITION_VALID_BIT;
    joints[2].pose.position.y=NAN;
    joints[3].pose.orientation.w=0;
    joints[4].pose.orientation.z=INFINITY;
    joints[5].pose.position.x=100;
    partial.set(1,joints,.999f);
    assert(partial.mask[1]==(0x3ffffff&~63));
    for (int i=0;i<1+6*7;++i) assert(partial.data[HandSample::stride+i]==0);
}

constexpr bool pacingPolicy() {
    using namespace pacing;
    constexpr int64_t second=1000000000;
    if (block(12*second-1)!=-1 || block(108*second)!=-1 || mode(-1)!=Mode::Original) return false;
    constexpr Mode expected[]={Mode::Original,Mode::Deadline,Mode::Carry,
                                Mode::Deadline,Mode::Carry,Mode::Original};
    for (int i=0;i<6;++i) {
        if (mode(block((12+16*i)*second))!=expected[i] ||
            mode(block((28+16*i)*second-1))!=expected[i]) return false;
    }
    if (deadline(second,second+9000000,3000)!=second+3000000 ||
        deadline(second,second+12000,3000)!=second+12000 ||
        deadline(second,0,3000)!=0) return false;
    for(int n=0;n<=32;++n) {
        if (next(Mode::Original,n) || next(Mode::Deadline,n) ||
            next(Mode::Carry,n)!=(n==1 || n==2)) return false;
    }
    if (pairBlock(10*second-1)!=-1 || pairBlock(66*second)!=-1 || pairMode(-1)!=Mode::Original) return false;
    for(int i=0;i<8;++i) {
        const auto want=(i==1 || i==2 || i==4 || i==7)?Mode::Balanced:Mode::Original;
        if (pairMode(pairBlock((10+i*7)*second))!=want ||
            pairMode(pairBlock((17+i*7)*second-1))!=want) return false;
    }
    if (balancedDeadline(second,0)!=0 || balancedDeadline(second,second+9000000)!=second+6000000 ||
        balancedDeadline(second,second+3750000)!=second+3000000) return false;
    if (!keepPair(1000000,12000000,16999999) || keepPair(1000000,12000000,17000000) ||
        keepPair(1000000,22000000,23000000) || keepPair(2,1,3)) return false;
    if (defaultMode(true,90)!=Mode::Balanced || defaultMode(false,90)!=Mode::Original ||
        defaultMode(true,72)!=Mode::Original) return false;
    if (trialBlock(Trial::None,65*second)!=-1 ||
        trialMode(Trial::None,-1,Mode::Balanced)!=Mode::Balanced ||
        trialMode(Trial::Pairs,-1,Mode::Balanced)!=Mode::Balanced ||
        trialMode(Trial::Timing,-1,Mode::Balanced)!=Mode::Balanced ||
        windowNs(Trial::None,-1)!=5000000) return false;
    constexpr auto trial=Trial::Threshold;
    constexpr int windows[]{5,2,2,5,2,5,5,2,5,2,2,5};
    if (trialBlock(trial,12*second-1)!=-1 || trialBlock(trial,132*second)!=-1 ||
        windowNs(trial,-1)!=standardWindowNs || windowNs(trial,12)!=standardWindowNs ||
        traceDuration(trial)!=134*second) return false;
    for (int i=0;i<12;++i) {
        const auto start=(12+10*i)*second;
        if (trialBlock(trial,start)!=i || trialBlock(trial,start+10*second-1)!=i ||
            windowNs(trial,i)!=windows[i]*1000000 || trialMode(trial,i,Mode::Balanced)!=Mode::Balanced)
            return false;
    }
    if (!keepPair(1000000,12000000,13999999,tightWindowNs) ||
        keepPair(1000000,12000000,14000000,tightWindowNs) ||
        keepPair(1000000,22000000,23000000,tightWindowNs)) return false;
    return true;
}
static_assert(pacingPolicy());

constexpr bool layerSchedule() {
    using namespace pacing;
    constexpr auto first=Trial::Layers,second=Trial::LayersReverse;
    if (layerTrial(Trial::Threshold) || layerProfile(Trial::None,1)!=2) return false;
    int seen[6]{};
    for (int i=0;i<12;++i) {
        const int p=layerProfile(first,i);
        if (p<0 || p>=6 || layerProfile(second,11-i)!=p) return false;
        ++seen[p];
        for (auto trial:{first,second}) {
            const int64_t start=(12+10*i)*1000000000LL;
            if (trialBlock(trial,start-1)!=i-1 || trialBlock(trial,start)!=i ||
                trialBlock(trial,132000000000LL)!=-1 || traceDuration(trial)!=134000000000LL ||
                layerProfile(trial,-1)!=2 || layerProfile(trial,12)!=2 ||
                windowNs(trial,i)!=standardWindowNs || trialMode(trial,i,Mode::Balanced)!=Mode::Balanced)
                return false;
        }
    }
    for (int count:seen) if (count!=2) return false;
    return true;
}
static_assert(layerSchedule());
constexpr XrQuaternionf identityQ{0,0,0,1};
constexpr VideoLayout video{3840,1776,3840,3552,1.f,1.f/3};
constexpr XrVector4f crop{0,0,1,1};

void closeTo(float a,float b) {
    assert(std::abs(a-b)<2e-6f);
}

void expect(const Push& wide,float left,float right,float up,float down) {
    XrFovf f{};
    assert(detailFov(wide,f));
    closeTo(tanf(f.angleLeft),left);
    closeTo(tanf(f.angleRight),right);
    closeTo(tanf(f.angleUp),up);
    closeTo(tanf(f.angleDown),down);
}

Push centered() {
    Push p{};
    p.rotation=identityQ;
    p.fov=p.optics={-1,1,1,-1};
    p.packing={1440,1332,1920,1776};
    return p;
}

void focusGrid() {
    auto p=centered();
    // Every allowed per-eye origin, including tiles entirely off axis.
    for (int x=0;x<=2880;x+=36) for (int y=0;y<=2664;y+=36) {
        p.packing.x=float(x);
        p.packing.y=float(y);
        float left=x/1920.f-1,up=1-y/1776.f;
        expect(p,left,left+.5f,up,up-.5f);
    }
}

void narrowFocusGrid() {
    auto p=centered();
    p.packing={0,0,2224,2056};
    p.fov=p.optics={-1.0912549f,1.0912549f,.9324737f,-.9324737f};
    // Same decoder extent as VID1, but C must have a smaller field of view.
    for (int x=0;x<=2880;x+=36) for (int y=0;y<=2664;y+=36) {
        p.packing.x=float(x);
        p.packing.y=float(y);
        XrFovf f{};
        assert(detailFov(p,f,true));
        for (bool vertical:{false,true}) {
            const float lo=vertical?p.optics.z:p.optics.x,hi=vertical?p.optics.w:p.optics.y;
            const float density=vertical?7104.f:7680.f,extent=vertical?1472.f:1592.f;
            const float mid=(vertical?y:x)/(.5f*density)+.125f;
            const float start=tanf(vertical?f.angleUp:f.angleLeft),end=tanf(vertical?f.angleDown:f.angleRight);
            for (float t:{0.f,.25f,.5f,.75f,1.f}) {
                const float slope=start+(end-start)*t;
                const float uv=(slope-lo)/(hi-lo);
                const float error=(uv-mid)*density*1.25f-(t-.5f)*extent;
                assert(std::abs(error)<.005f);
            }
        }
    }
}

void latePose() {
    auto p=centered();
    constexpr float a=.24f;
    p.rotation={0,sinf(a/2),0,cosf(a/2)};
    const float dy=.25f/(cosf(a)-.25f*sinf(a));
    expect(p,tanf(a-atanf(.25f)),tanf(a+atanf(.25f)),dy,-dy);
    // With roll the extrema lie on four distinct corners.
    p.rotation={0,0,sinf(a/2),cosf(a/2)};
    const float extent=.25f*(cosf(a)+sinf(a));
    expect(p,-extent,extent,extent,-extent);
}

void stereo() {
    Meta m{};
    m.position={1,2,3};
    m.orientation=identityQ;
    m.eyes[0]={{-1.2f,.8f,1,-1},{-.032f,0,0},identityQ};
    m.eyes[1]={{-.8f,1.2f,.9f,-1.1f},{.032f,0,0},identityQ};
    m.focus[0]={720,684}; // FRM9 positions are quantized to multiples of 36.
    m.focus[1]={2160,1332};
    XrView v{};
    v.pose.orientation=identityQ;
    v.fov={-1,1,1,-1};
    // A translated head and a different current IPD must leave each eye's
    // source tile at its original angular coordinates.
    v.pose.position={1.12f-.035f,1.94f,3.3f};
    auto left=project(m,v,0,video,crop).sampling;
    const float up=1-684.f/1776;
    closeTo(left.settings.y,0);
    expect(left,-.825f,-.325f,up,up-.5f);
    v.pose.position.x=1.12f+.035f;
    // The reference grid is independent of decoder size, PC supersampling and crop.
    auto right=project(m,v,1,{7680,3552,7680,7104,1.f,1.f/3},{.01f,.02f,.97f,.95f}).sampling;
    closeTo(right.settings.y,1);
    expect(right,.325f,.825f,.15f,-.35f);
}

void legendProjection(const aadt_profile::Profile& profile) {
    const auto side=profile.render;
    const VideoLayout legend{int(profile.width),int(profile.height),int(side),int(side),
                             1.f,profile.outer*.001f,false,true};
    Meta m{};
    m.opacity=.625f;
    m.orientation=identityQ;
    m.eyes[0]={{-1.2f,.8f,1,-1},{-.032f,0,0},identityQ};
    m.eyes[1]={{-.8f,1.2f,1,-1},{.032f,0,0},identityQ};
    m.focus[0]={float(profile.first),float(profile.last)};
    m.focus[1]={float(profile.last),float(profile.first)};
    XrView view{};
    view.pose.orientation={0,sinf(.1f),0,cosf(.1f)};
    view.fov={-.85f,.9f,.7f,-.9f};
    for (unsigned eye=0;eye<2;eye++) {
        XrVector4f codedCrop=eye?XrVector4f{.01f,.02f,.97f,.95f}:crop;
        auto v=project(m,view,eye,legend,codedCrop);
        const auto& p=v.sampling;
        assert(p.settings.x==2 && p.settings.y==eye);
        assert(p.packing.x==m.focus[eye].x && p.packing.y==m.focus[eye].y);
        assert(p.packing.z==profile.width && p.packing.w==profile.height);
        assert(p.settings.z==m.opacity);
        auto display=p;
        VideoMix{}.apply(display);
        assert(display.settings.x==1 && display.settings.y==eye && display.settings.z==m.opacity);
        VideoMix{.25f,.4f}.apply(display);
        assert(display.settings.x==.4f && display.settings.y==eye && display.settings.z==.75f*m.opacity);
        display=p;
        VideoMix{1.f,0.f}.apply(display);
        assert(display.settings.x==0 && display.settings.z==0 && p.settings.z==m.opacity);
        display=p;
        display.settings.w=0;
        VideoMix{0.f,1.f,true,true,true}.apply(display);
        assert(display.settings.z==m.opacity && display.settings.w==3.f);
        display.settings.w=0;
        VideoMix{1.f,1.f,true,true,true}.apply(display);
        assert(display.settings.z==0 && display.settings.w==2.f);
        display.settings.w=1;
        VideoMix{1.f,1.f,false,true,true}.apply(display);
        assert(display.settings.w==1.f);
        auto square=legend;
        square.height=square.width;
        const auto trial=project(m,view,eye,square,codedCrop).sampling;
        assert(trial.packing.z==profile.width && trial.packing.w==profile.width);
        assert(trial.settings.z==m.opacity);
        assert(trial.packing.x==p.packing.x && trial.packing.y==p.packing.y);
        assert(p.crop.x==codedCrop.x && p.crop.w==codedCrop.w);
        closeTo(tanf(v.fov.angleLeft),m.eyes[eye].fov.x);
        closeTo(v.pose.orientation.y,0);
        closeTo(p.rotation.w,1);
        XrFovf detail{};
        assert(!detailFov(p,detail));
    }
    XrSystemGraphicsProperties xr{};
    xr.maxLayerCount=1;
    xr.maxSwapchainImageWidth=xr.maxSwapchainImageHeight=side;
    const auto plan=projection::legendPlan(xr,{side,side},profile);
    assert(plan.wide.width==side && plan.wide.height==side && plan.detail==projection::Size{});
    assert(!projection::legendPlan(xr,{side-1,side},profile).wide.width);
    assert(!projection::legendPlan(xr,{side,side},aadt_profile::profile(side-1)).wide.width);
    --xr.maxSwapchainImageHeight;
    assert(!projection::legendPlan(xr,{8192,8192},profile).wide.width);
}

void stereoPairing() {
    struct Image { unsigned eye; int64_t stamp; bool ready; };
    using Handle=std::unique_ptr<Image>;
    StereoPairs<Handle> queue;
    std::array<Handle,2> output{};
    auto push=[&](unsigned eye,int64_t stamp,bool ready=true) {
        queue.push(eye,stamp,std::make_unique<Image>(Image{eye,stamp,ready}));
    };
    auto take=[&] {
        auto stamp=queue.take(output,[](const Handle& left,const Handle& right) {
            assert(left->stamp==right->stamp && left->eye==0 && right->eye==1);
            return left->ready && right->ready;
        });
        if (stamp) assert(output[0]->stamp==stamp && output[1]->stamp==stamp);
        return stamp;
    };
    // Even a one-nanosecond difference is not a match.
    push(0,1000); push(1,1001);
    assert(!take() && queue.pending());
    push(0,2000); push(1,2000);
    assert(take()==2000 && queue.paired==1 && !queue.pending());
    assert(queue.dropped[0]==1 && queue.dropped[1]==1);
    push(1,3000); push(1,3000); push(0,2000);
    assert(!take() && output[0]->stamp==2000 && output[1]->stamp==2000);
    push(0,3000); push(0,4000); push(1,4000,false);
    assert(take()==3000 && !take() && queue.pending());
    // The pending pair survives its fence timeout.
    assert(queue.take(output,[](const Handle&,Handle& right){right->ready=true;return true;})==4000);
    assert(!queue.pending());
    push(0,6000); push(0,5000); push(1,5000); push(1,6000);
    assert(take()==6000 && !queue.pending());
    for (int i=7;i<=100;i++) push(0,i*1000);
    push(1,97000);
    assert(!take() && output[0]->stamp==6000 && output[1]->stamp==6000);
    push(1,98000);
    assert(take()==98000 && queue.pending());
    push(1,100000);
    assert(take()==100000 && !queue.pending() && queue.paired==6);
    push(0,101000); queue.clear();
    assert(!queue.pending());
}

void stereoRetention() {
    using Buffer=std::unique_ptr<int64_t>;
    constexpr int64_t now=50000000;
    // Timestamps belong to the image callbacks. In particular a right-eye
    // lag can move pair completion into the 5 ms window while the left
    // buffer alone is much older.
    auto check=[](int64_t olderAge,int64_t newerAge,int64_t window,int64_t blocked,int64_t expected) {
        StereoPairs<Buffer> queue;
        std::array<Buffer,2> output{};
        auto push=[&](unsigned eye,int64_t pts,int64_t age) {
            queue.push(eye,pts,std::make_unique<int64_t>(pts),now-age);
        };
        push(0,1,33000000); push(1,1,olderAge);
        push(0,2,11000000); push(1,2,newerAge);
        push(0,3,100000); // Do not count a lone left eye.
        pacing::Pick timing{};
        timing.pairWindowNs=window;
        auto ready=[&](const Buffer& l,const Buffer& r){return *l==*r && *l!=blocked;};
        assert(queue.take(output,ready,now,&timing)==expected);
        assert(timing.queued==2 && timing.next==(expected==1 && !blocked));
        if (expected==1) {
            blocked=0;
            assert(queue.take(output,ready,now+11000000,&timing)==2);
            assert(timing.queued==1 && !timing.next);
        }
        assert(!queue.take(output,ready,now+12000000,&timing));
        push(1,3,0);
        assert(queue.take(output,ready,now+12000000,&timing)==3);
        assert(!queue.pending());
    };
    constexpr auto window=pacing::standardWindowNs;
    check(21999999,4999999,window,0,1);
    check(22000000,1000000,window,0,2);
    check(12000000,5000000,window,0,2);
    check(12000000,1000000,0,0,2);
    check(12000000,1000000,window,1,2);
    check(12000000,6000000,window,2,1);
    check(1000000,2000000,window,0,2);
}

// A roll changes the phase across the height of a grating. Deferring rotation
// must keep the decoded picture on the same sampling grid, without locking it
// to the headset. Verify noncommuting eye cant, head pitch and late roll.
void rotationHandoff() {
    Meta m{};
    m.position={1,2,3};
    m.orientation={sinf(.18f),0,0,cosf(.18f)};
    constexpr VideoLayout packed{4224,1952,4224,3904,1.f,.333f};
    for (unsigned i=0;i<2;i++) {
        const float sign=i?-1.f:1.f;
        const XrQuaternionf eye{0,sign*sinf(.012f),0,cosf(.012f)};
        auto& src=m.eyes[i];
        src={{-1.1f,.9f,.87f,-.96f},{-.032f*sign,0,0},eye};
        m.focus[i]={1440.f+sign*144,1332};
        const auto offset=rotate(m.orientation,src.position);
        const auto orientation=compose(m.orientation,eye);
        XrView v{};
        v.pose.position={1+offset.x,2+offset.y,3+offset.z};
        v.fov={-.81f,.75f,.72f,-.82f};
        for (float roll:{-.09f,-.00175f,0.f,.00175f,.09f}) {
            v.pose.orientation=compose(m.orientation,compose({0,0,sinf(roll/2),cosf(roll/2)},eye));
            m.openxrRotation=0;
            auto old=project(m,v,i,packed,crop);
            closeTo(old.pose.orientation.z,v.pose.orientation.z);
            closeTo(old.sampling.fov.x,tanf(v.fov.angleLeft));
            m.openxrRotation=1;
            auto xr=project(m,v,i,packed,crop);
            closeTo(xr.pose.orientation.x,orientation.x);
            closeTo(xr.pose.orientation.y,orientation.y);
            closeTo(xr.pose.orientation.z,orientation.z);
            closeTo(xr.pose.orientation.w,orientation.w);
            closeTo(tanf(xr.fov.angleLeft),src.fov.x);
            closeTo(tanf(xr.fov.angleRight),src.fov.y);
            closeTo(tanf(xr.fov.angleUp),src.fov.z);
            closeTo(tanf(xr.fov.angleDown),src.fov.w);
            const auto& p=xr.sampling;
            assert(p.rotation.x==0 && p.rotation.y==0 && p.rotation.z==0 && p.rotation.w==1);
            const float left=src.fov.x+2*m.focus[i].x/3840.f;
            expect(p,left,left+.5f,.87f-1.83f*.375f,.87f-1.83f*.625f);
            const VideoLayout narrow{4448,2056,7680,7104,1.f,.25f,true};
            auto c=project(m,v,i,narrow,crop);
            XrFovf detail{};
            assert(detailFov(c.sampling,detail,narrow.narrowAtlas));
            closeTo(c.pose.orientation.z,orientation.z);
            closeTo(tanf(detail.angleLeft),left+.25f-1592.f/(1.25f*7680.f));
            closeTo(tanf(detail.angleDown),.87f-1.83f*(.5f+1472.f/(2*1.25f*7104.f)));
            // Applying the pose delta once at composition gives the original
            // shader ray. A current pose with a zero shader delta would fail.
            const XrVector3f ray{.15f,.11f,-1};
            auto a=rotate(old.sampling.rotation,ray);
            auto b=rotate(inverse(xr.pose.orientation),rotate(v.pose.orientation,ray));
            closeTo(a.x,b.x); closeTo(a.y,b.y); closeTo(a.z,b.z);
        }
        // A later eye position changes the submitted pose, but neither the
        // source rays nor the derived detail bounds, even on a reused frame.
        auto moved=v;
        moved.pose.position.x+=.06f;
        moved.pose.position.y-=.02f;
        moved.pose.position.z-=.03f;
        for (float mode:{0.f,1.f}) for (VideoLayout layout:{packed,VideoLayout{4448,2056,7680,7104,1,.25f,true}}) {
            m.openxrRotation=mode;
            const auto before=project(m,v,i,layout,crop);
            const auto after=project(m,moved,i,layout,crop);
            closeTo(after.pose.position.x,moved.pose.position.x);
            closeTo(after.pose.position.y,moved.pose.position.y);
            closeTo(after.pose.position.z,moved.pose.position.z);
            closeTo(after.sampling.settings.y,float(i));
            assert(std::memcmp(&before.sampling,&after.sampling,sizeof(Push))==0);
            XrFovf oldDetail{},newDetail{};
            assert(detailFov(before.sampling,oldDetail,layout.narrowAtlas));
            assert(detailFov(after.sampling,newDetail,layout.narrowAtlas));
            closeTo(oldDetail.angleLeft,newDetail.angleLeft);
            closeTo(oldDetail.angleRight,newDetail.angleRight);
            closeTo(oldDetail.angleUp,newDetail.angleUp);
            closeTo(oldDetail.angleDown,newDetail.angleDown);
        }
        XrFovf detail{};
        // The same handoff is valid for a single uniform layer.
        m.openxrRotation=1;
        m.uniform=1;
        auto flat=project(m,v,i,{7680,3552,3840,3552,1,1},crop);
        auto flatMoved=project(m,moved,i,{7680,3552,3840,3552,1,1},crop);
        assert(std::memcmp(&flat.sampling,&flatMoved.sampling,sizeof(Push))==0);
        closeTo(flat.sampling.settings.y,float(i));
        assert(!detailFov(flat.sampling,detail));
        closeTo(flat.pose.orientation.z,orientation.z);
        closeTo(flat.sampling.rotation.w,1);
        m.uniform=0;
    }
}

void clippingAndInvalid() {
    auto p=centered();
    p.fov={-.1f,.6f,.2f,-1};
    expect(p,-.1f,.25f,.2f,-.25f);
    XrFovf result{};
    p.packing.x=0;
    assert(!detailFov(p,result)); // Entirely outside current view.
    p=centered();
    p.rotation={0,1,0,0};
    assert(!detailFov(p,result));
    p=centered();
    p.optics.x=p.optics.y;
    assert(!detailFov(p,result));
    p=centered();
    p.settings.x=1;
    assert(!detailFov(p,result));
    p=centered();
    p.packing.y=2665;
    assert(!detailFov(p,result));
    p=centered();
    p.rotation.y=std::numeric_limits<float>::quiet_NaN();
    assert(!detailFov(p,result));
}

using projection::Size;

// Simulate the B3110 runtime and PC scaling. Scale units are half a percent.
projection::Sizes headset(uint32_t scale) {
    XrViewConfigurationView eyes[2]{};
    for (auto& eye:eyes) {
        eye.maxImageRectWidth=4160;
        eye.maxImageRectHeight=3552;
        eye.recommendedImageRectWidth=2592;
        eye.recommendedImageRectHeight=2400;
    }
    XrSystemGraphicsProperties xr{};
    xr.maxSwapchainImageWidth=xr.maxSwapchainImageHeight=8192;
    return projection::choose(eyes,xr,{8192,8192},
        (3840*scale+800)/1600*8,(3552*scale+800)/1600*8);
}

void layerSizes() {
    const auto full=headset(400);
    auto single=[&](float inner,float outer,uint32_t count) {
        auto l=projection::layers(full,{3840,3552},inner,outer,count);
        assert(l.wide==full.selected && l.detail==Size{});
    };
    single(1,1,16);
    single(1,.333f,1);
    single(1,.333f,0);

    // Per-eye coded sizes from VID1 after 8-pixel rounding and transport caps.
    auto check=[](uint32_t scale,Size coded,int inner,int outer,Size wide,Size detail) {
        auto l=projection::layers(headset(scale),coded,inner*.001f,outer*.001f,2);
        assert(l.wide==wide && l.detail==detail);
    };
    check(50, {360,336},  750,250,{960,888},  {240,224});
    check(100,{960,888}, 1000,333,{1920,1776},{608,560});
    check(200,{1920,1776},1000,333,{2592,2400},{1208,1112}); // 100%
    check(250,{2520,2328},870,410,{2592,2400},{1312,1208});
    check(300,{2880,2664},1000,333,{2592,2400},{1808,1672}); // 150%
    check(400,{3840,3552},1000,333,{2592,2400},{2408,2224}); // 200%
    check(400,{3840,3552},1000,667,{3416,3160},{1600,1480});
    check(400,{3840,3552},1000,670,{3424,3168},{1600,1480});

    // A smaller runtime limit wins over alignment and the requested margin.
    const Size limit{1231,999};
    auto clipped=projection::layers({limit,limit,limit},{3840,3552},1,.333f,16);
    assert(clipped.wide==limit && clipped.detail==limit);

    // The layout bit, not the image size, selects the fixed C plan.
    auto c=projection::layers(full,{2224,2056},1,.25f,2,true);
    assert((c.wide==Size{2592,2400} && c.detail==Size{1592,1472}));
    auto singleC=projection::layers(full,{2224,2056},1,.25f,1,true);
    assert(singleC.wide==full.selected && singleC.detail==Size{});
    auto smallC=projection::layers({limit,limit,limit},{2224,2056},1,.25f,2,true);
    assert(smallC.wide==limit && smallC.detail==Size{});
}

void allPanelProfiles() {
    for (uint32_t scale=50;scale<=400;scale+=5) {
        auto sizes=headset(scale);
        for (uint32_t i=75;i<=100;i++) for (uint32_t o=25;o<=67;o++) {
            const uint32_t inner=i*10,outer=o==33 ? 333 : o==67 ? 667 : o*10;
            const uint32_t sum=inner+3*outer;
            auto coded=[&](uint32_t native) {
                const auto render=(native*scale+800)/1600*8;
                return std::min(native,(render*sum+16000)/32000*8);
            };
            const Size encoded{coded(3840),coded(3552)};
            auto l=projection::layers(sizes,encoded,inner*.001f,outer*.001f,16);
            auto axis=[&](uint32_t Size::*dim) {
                const auto wide=l.wide.*dim,detail=l.detail.*dim,selected=sizes.selected.*dim;
                assert(wide>=std::min(selected,sizes.recommended.*dim) && wide<=selected);
                assert(wide<=sizes.limit.*dim && detail<=sizes.limit.*dim);
                assert(detail%8==0 && detail*4>=selected);
                // Exact integer lower bound: quarter-width tile at the actual
                // coded density, with 25% headroom for late reprojection.
                assert(4*detail*sum>=5*(encoded.*dim)*inner);
            };
            axis(&Size::width);
            axis(&Size::height);
        }
    }
}
}

int main() {
    opaqueCoverage();
    handSamples();
    focusGrid();
    narrowFocusGrid();
    latePose();
    stereo();
    for (auto side:aadt_profile::sizes) legendProjection(aadt_profile::profile(side));
    stereoPairing();
    stereoRetention();
    rotationHandoff();
    clippingAndInvalid();
    layerSizes();
    allPanelProfiles();
}
