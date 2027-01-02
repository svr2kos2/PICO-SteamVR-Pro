// Run with test.ps1 on Windows, or compile as C++20 with OpenXR headers.
#include "../../../cpp/geometry.hpp"
#include "../../../cpp/passthrough_notice.hpp"
#include "../../../cpp/passthrough_follow.hpp"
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
        VideoLayout v{int(t.width),int(square?t.width:t.height),int(size),int(size),1.f,.4f};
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
    if (defaultMode(90)!=Mode::Balanced || defaultMode(72)!=Mode::Original) return false;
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

void closeTo(float a,float b) {
    assert(std::abs(a-b)<2e-6f);
}

void legendProjection(const aadt_profile::Profile& profile) {
    const auto side=profile.render;
    const VideoLayout legend{int(profile.width),int(profile.height),int(side),int(side),
                             1.f,profile.outer*.001f};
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
        constexpr XrVector4f crop{0,0,1,1};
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
}

void passthroughNotice() {
    PassthroughNotice hud;
    VideoMix mix;
    mix.protectOverlay=true;
    hud.update(mix,false,false,true,1);
    assert(!hud.visible(1)); // No startup notification.
    mix.arms=true;
    hud.update(mix,true,true,true,2);
    assert(hud.label==hud.arms && hud.visible(2));
    mix.passthrough=.999f;
    hud.update(mix,true,true,true,3);
    assert(hud.label==99);
    mix.passthrough=1;
    hud.update(mix,true,true,true,4);
    assert(hud.label==hud.overlays);
    mix.protectOverlay=false;
    hud.update(mix,true,true,true,5);
    assert(hud.label==hud.pure);
    hud.update(mix,true,true,true,1'000'000'005);
    assert(hud.visible(1'000'000'005) && !hud.visible(1'100'000'005));
    hud.update(mix,true,true,true,1'200'000'005,true);
    assert(hud.visible(1'200'000'005));
    hud.update(mix,false,false,true,2'000'000'000);
    assert(hud.label==hud.unavailable);
    hud.update({},false,false,true,2'000'000'001);
    assert(hud.label==hud.off && hud.visible(2'000'000'001));
    hud.update({},false,false,false,2'000'000'002);
    assert(!hud.visible(2'000'000'002));
}

void passthroughFollow() {
    constexpr XrTime start=1'000'000'000;
    constexpr float halfPi=1.57079633f;
    const auto near=[](float a,float b){return std::abs(a-b)<.0001f;};
    const auto yaw=[](float angle) {
        return XrQuaternionf{0,std::sin(angle*.5f),0,std::cos(angle*.5f)};
    };
    const XrPosef forward{yaw(0),{0,1,0}};
    const XrPosef turned{yaw(halfPi),{.4f,1,0}};
    for (int hz:{30,72,90,120}) {
        PassthroughFollow follow;
        auto p=follow.update(forward,start);
        assert(near(p.position.y,1.516f) && near(p.position.z,-1.35f));
        // Identical angular and positional response, independent of frame cadence.
        for (int i=1;i*1000<210*hz;++i)
            follow.update(turned,start+i*1'000'000'000LL/hz);
        p=follow.update(turned,start+210'000'000);
        const auto dir=rotate(p.orientation,{0,0,-1});
        assert(near(dir.x,-.70710678f) && near(dir.z,-.70710678f));
        assert(near(p.position.x,.2f+1.35f*dir.x) && near(p.position.z,1.35f*dir.z));
        // Stale samples and a new appearance must not sweep from the old pose.
        p=follow.update(turned,start+500'000'000);
        assert(near(p.position.x,-.95f) && near(p.position.z,0));
        follow.reset();
        p=follow.update(forward,start+510'000'000);
        assert(near(p.position.x,0) && near(p.position.z,-1.35f));
    }
    PassthroughFollow follow;
    follow.update({yaw(halfPi*1.98f),{}},start);
    auto p=follow.update({yaw(-halfPi*1.98f),{}},start+10'000'000);
    assert(p.position.z>1.34f); // Shortest path across the yaw wrap.
    follow.reset();
    follow.update(forward,start);
    p=follow.update({{0,0,0,-1},forward.position},start+10'000'000);
    assert(near(p.position.z,-1.35f)); // q and -q denote the same orientation.
}

int main() {
    passthroughFollow();
    passthroughNotice();
    opaqueCoverage();
    handSamples();
    for (auto side:aadt_profile::sizes) legendProjection(aadt_profile::profile(side));
    stereoPairing();
    stereoRetention();
}
