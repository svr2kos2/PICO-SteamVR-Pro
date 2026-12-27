#ifdef NDEBUG
#undef NDEBUG
#endif
#include "bridge.h"
#include "eye_space.h"
#include <cassert>
#include <cstdio>

using psvrp_quad::geometry;
using psvrp_quad::Size;

static constexpr bool matches(const pvr1::VideoConfig& video, Size wide, Size detail) {
    const auto g = geometry(video);
    return g.wide.width == wide.width && g.wide.height == wide.height &&
           g.detail.width == detail.width && g.detail.height == detail.height;
}

// 50%, 100%, 200% with 100% center and the UI's 33% (333 per mille).
// The 50% inset height is exactly 444, so the tie must round up to 448.
static_assert(matches({1920,1776,1920,888,1000,333,1,0}, {640,592}, {480,448}));
static_assert(matches({3840,3552,3840,1776,1000,333,1,1}, {1280,1184}, {960,888}));
static_assert(matches({7680,7104,7680,3552,1000,333,1,3}, {2560,2368}, {1920,1776}));

// Project Wingman packs the two wide views followed by both insets.
constexpr auto packed = geometry({1920,1776,1920,888,1000,333,1,0});
static_assert(packed.strip().width == 2240 && packed.strip().height == 592);
static_assert(packed.left(0) == 0 && packed.left(1) == 640);
static_assert(packed.left(2) == 1280 && packed.left(3) == 1760);
static_assert(packed.left(3) + packed.detail.width == packed.strip().width);

// Minimum settings, intermediate independent sliders, capped supersampling.
static_assert(matches({960,888,720,336,750,250,5,0}, {240,224}, {184,168}));
static_assert(matches({4800,4440,5040,2328,870,410,3,1}, {1968,1824}, {1048,968}));
static_assert(matches({7680,7104,7680,3552,1000,667,1,3}, {5120,4736}, {1920,1776}));
static_assert(matches({7680,7104,7680,3552,1000,670,1,3}, {5144,4760}, {1920,1776}));

// Uniform video and inconsistent packet dimensions must not advertise four views.
static_assert(matches(pvr1::default_video, {}, {}));
static_assert(matches({3840,3552,7680,3552,1000,1000,1,1}, {}, {}));
static_assert(matches({3840,3552,3840,1784,1000,333,1,1}, {}, {}));

static void gazeSnapshots() {
    psvrp_quad::GazeSlot slot{};
    const uint64_t ns=0x12345678123ull;
    assert(!slot.load(0).ns);
    slot.store({ns,UINT32_MAX-40,{.6f,0.f,-.8f}});
    auto ray=slot.load(49);
    assert(ray.ns==ns && ray.direction[0]==.6f);
    assert(!slot.load(50).ns); // 91 ms since the original PC sample, even across tick rollover
    ++slot.sequence;
    assert(!slot.load(49).ns); // writer in progress
    slot.store({});
    assert(!slot.load(49).ns);
}

static void combinedEye() {
    using namespace psvrp_quad;
    EyeSpaces spaces;
    auto a=reinterpret_cast<XrSession>(1ull),b=reinterpret_cast<XrSession>(2ull);
    auto first=reinterpret_cast<XrSpace>(3ull),second=reinterpret_cast<XrSpace>(4ull);
    const XrPosef identity{{0,0,0,1},{}};
    XrPosef offset=identity;
    offset.position.z=-1;
    spaces.add(a,first,identity);
    spaces.add(b,second,offset);
    constexpr XrSpaceLocationFlags tracked=XR_SPACE_LOCATION_ORIENTATION_VALID_BIT |
        XR_SPACE_LOCATION_ORIENTATION_TRACKED_BIT | XR_SPACE_LOCATION_POSITION_VALID_BIT |
        XR_SPACE_LOCATION_POSITION_TRACKED_BIT;
    auto flags=tracked;
    const Gaze right{1,1,{.6f,0,-.8f}};
    auto pose=offset;
    EyeSpaces::locate(spaces.find(second),{},right,flags,pose);
    assert(flags==tracked && std::abs(pose.position.x-.6f)<1e-5f &&
           std::abs(pose.position.z+.8f)<1e-5f && pose.orientation.y<0);
    EyeSpaces::locate({},spaces.find(first),right,flags,pose);
    assert(std::abs(pose.position.x)<1e-5f && std::abs(pose.position.z+1)<1e-5f &&
           std::abs(pose.orientation.w-1)<1e-5f);
    pose={{0,0,.70710678f,.70710678f},{1,2,3}};
    EyeSpaces::locate(spaces.find(first),{},Gaze{2,2,{0,.6f,-.8f}},flags,pose);
    assert(pose.orientation.x>0 && pose.orientation.y>0 && pose.position.x==1);
    EyeSpaces::locate(spaces.find(first),{},{},flags,pose);
    assert(!flags && pose.orientation.w==1);
    flags=XR_SPACE_LOCATION_POSITION_VALID_BIT;
    EyeSpaces::locate(spaces.find(first),{},right,flags,pose);
    assert(!flags);
    spaces.clearSession(a);
    assert(!spaces.find(first) && spaces.find(second));
    spaces.remove(second);
    assert(!spaces.find(second));
}

static void quadProjections() {
    using namespace psvrp_quad;
    Mapping writer;
    const DWORD pid=GetCurrentProcessId();
    assert(writer.connect(pid,true));
    auto& q=*writer.data;
    q.owner=pid;
    q.video={1920,1776,1920,888,1000,333,1,3};
    q.rotation[0][3]=q.rotation[1][3]=1.f;
    Bridge layer;
    q.signature=0x32515650;
    assert(!layer.open(pid)); // incompatible queue
    q.signature=signature;
    assert(layer.open(pid));
    XrView views[4]{};
    views[0].fov=views[1].fov={-.785398f,.785398f,.785398f,-.785398f};
    auto locate=[&](XrTime time,bool dynamic=true) {
        layer.locate(time,dynamic,views);
        assert(views[2].fov.angleLeft==views[3].fov.angleLeft);
        return views[2].fov.angleLeft;
    };
    const auto center=locate(1);
    q.gaze.store({11,uint32_t(GetTickCount64()),{.6f,0.f,-.8f}});
    assert(!layer.renderingGaze(1).ns);
    assert(layer.renderingGaze(2).ns==11);
    q.gaze.store({12,uint32_t(GetTickCount64()),{-.6f,0.f,-.8f}});
    const auto right=locate(2);
    assert(right>center);
    assert(layer.renderingGaze(2).ns==11);
    assert(locate(2)==right); // late pose query retains the original projection
    assert(locate(3)<center);
    assert(locate(4,false)==center);
    q.gaze.store({13,uint32_t(GetTickCount64())-91u,{-.6f,0.f,-.8f}});
    assert(!layer.renderingGaze(5).ns);
    assert(locate(5)==center);
    q.gaze.store({});
    assert(locate(6)==center);
    q.gaze.store({14,uint32_t(GetTickCount64()),{-.6f,0.f,-.8f}});
    assert(locate(7)<center);
    XrCompositionLayerProjectionView submitted[4]{};
    for(unsigned i=0;i<4;++i){
        submitted[i].pose=views[i].pose;
        submitted[i].fov=views[i].fov;
    }
    CopyFrame first{};
    first.api=Api::dx12;
    first.session=17;
    first.image[0]={1,0};
    first.image[1]={2,1};
    assert(!layer.beginCopy(8,submitted,first)); // No projection for this time.
    submitted[3].pose.position.x=1;
    assert(!layer.beginCopy(7,submitted,first));
    submitted[3].pose.position.x=0;
    assert(layer.beginCopy(7,submitted,first));
    assert(q.copy.pid==pid && q.copy.session==17 && q.copy.gazeNs==14);
    CopyFrame repeat=first;
    assert(!layer.beginCopy(7,submitted,repeat)); // Do not replace an in-flight call.
    q.copy.consumed=1;
    assert(layer.endCopy(first) && first.consumed==1 && !q.copy.serial);
    assert(layer.beginCopy(7,submitted,repeat));
    assert(repeat.serial>first.serial && repeat.image[1].ready==first.image[1].ready);
    assert(!layer.endCopy(first)); // Old completion cannot clear the next call.
    assert(layer.endCopy(repeat) && !repeat.consumed);
    q.signature=0;
    assert(locate(8)==center);
    assert(!layer.renderingGaze(7).ns);
}

int main() {
    gazeSnapshots();
    combinedEye();
    quadProjections();
    std::puts("Quad view resolution, gaze and projection tests passed");
}
