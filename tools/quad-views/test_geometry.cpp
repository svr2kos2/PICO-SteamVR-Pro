#ifdef NDEBUG
#undef NDEBUG
#endif
#include "bridge.h"
#include "eye_space.h"
#include <cassert>
#include <cstdio>
#include <limits>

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
constexpr pvr1::VideoConfig legend{5184,5184,2176,3136,1000,400,1,11};
static_assert(matches(legend,{2072,2072},{1728,1728}));
static_assert(matches({1728,1728,896,1408,1000,600,1,27},{1040,1040},{576,576}));
static_assert(matches({7680,7104,4448,2056,1000,250,1,7},{},{}));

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

static void submittedProjections() {
    using namespace psvrp_quad;
    Mapping writer;
    const DWORD pid=GetCurrentProcessId();
    assert(writer.connect(pid,true));
    auto& q=*writer.data;
    q.owner=pid;
    q.rotation[0][3]=q.rotation[1][3]=1;
    q.signature=signature;
    for(bool atlas:{false,true}){
        q.video=atlas?pvr1::VideoConfig{1920,1776,1920,888,1000,333,1,3}:legend;
        q.activeRender=atlas?0:legend.render_width;
        Bridge layer;
        assert(layer.open(pid));
        XrView v[4]{};
        v[0].fov=v[1].fov={-.8f,.8f,.8f,-.8f};
        v[0].pose.orientation.w=v[1].pose.orientation.w=1;
        auto locate=[&](XrTime time,float x,bool dynamic=false){
            q.gaze.store({uint64_t(time*100),GetTickCount(),{x,0,-.8f}});
            layer.locate(time,dynamic,v);
        };
        locate(10,-.4f);
        assert(layer.renderingGaze(10).ns==1000);
        locate(11,.4f);
        assert(layer.renderingGaze(11).ns==1100);
        XrCompositionLayerProjectionView submitted[4]{};
        for(int j=0;j<4;++j){
            submitted[j].pose=v[j].pose;
            submitted[j].fov=v[j].fov;
        }
        auto shift=[&](float x,float y){
            for(int j=2;j<4;++j){
                auto& f=submitted[j].fov;
                f=v[j].fov;
                f.angleLeft+=x; f.angleRight+=x;
                f.angleUp+=y; f.angleDown+=y;
            }
        };
        shift(-.44f,.2f);
        CopyFrame copy{};
        copy.session=1;
        copy.api=Api::dx12;
        assert(!layer.beginCopy(9,submitted,copy));
        assert(!layer.beginCopy(10,submitted,copy,reinterpret_cast<XrSession>(1ull)));
        auto uv=[](float a){return .5f+.5f*std::tan(a)/std::tan(.8f);};
        auto approx=[](float a,float b){return std::abs(a-b)<1e-6f;};
        {
            assert(layer.beginCopy(10,submitted,copy));
            assert(copy.gazeNs==1000 && copy.region[0].u<.3f && copy.region[1].u<.3f);
            const auto& r=copy.region[0];
            assert(approx(r.u,uv(std::atan(-.5f))) && approx(r.v,.5f));
            assert(std::abs(r.x-uv(submitted[2].fov.angleLeft))<1e-6f);
            assert(std::abs(r.x+r.width-uv(submitted[2].fov.angleRight))<1e-6f);
            assert(std::abs(r.y-uv(-submitted[2].fov.angleUp))<1e-6f);
            assert(r.width>(atlas?.25f:.34f) && validProjection(copy,copy.render));
            assert(copy.crop[0].x==appProjection.x && legacyCrop(r).valid());
            auto malformed=copy;
            malformed.crop[1]={};
            assert(!validProjection(malformed,copy.render));
            assert(layer.endCopy(copy));
        }
        shift(.55f,0);
        copy.api=Api::vulkan;
        {
            assert(layer.beginCopy(11,submitted,copy));
            assert(copy.gazeNs==1100 && copy.region[0].u>.7f && copy.region[1].u>.7f);
            assert(copy.region[0].x+copy.region[0].width>1 && validProjection(copy,copy.render));
            assert(layer.endCopy(copy));
        }
        // Independently resized insets, modified wide FoV and a dynamic
        // recommendation. The unsnapped gaze is not the rectangle centre.
        locate(12,0,true);
        submitted[0].fov={-.7f,.92f,.6f,-.72f};
        submitted[2].fov={-.5f,.1f,.3f,-.1f};
        submitted[3].fov={-.05f,.08f,.07f,-.2f};
        assert(layer.beginCopy(12,submitted,copy));
        const auto& left=copy.region[0];
        const auto& right=copy.region[1];
        const auto span=std::tan(.92f)+std::tan(.7f);
        assert(approx(left.width,(std::tan(.1f)+std::tan(.5f))/span));
        assert(approx(left.u,std::tan(.7f)/span) && approx(right.u,.5f));
        assert(approx(right.x,uv(-.05f)) && approx(right.y+right.height,uv(.2f)));
        assert(copy.gazeNs==1200 && validProjection(copy,copy.render));
        assert(layer.endCopy(copy));
        // Motion alone must not report tracking. Clamp the encoder's
        // target without moving the app's projection.
        locate(13,-.4f);
        assert(layer.beginCopy(13,submitted,copy));
        assert(!copy.gazeNs && right.u==right.x && approx(right.x,uv(-.05f)));
        assert(layer.endCopy(copy));
        q.gaze.store({});
        layer.locate(14,true,v);
        assert(layer.beginCopy(14,submitted,copy));
        assert(!copy.gazeNs && approx(right.u,right.x+right.width*.5f));
        assert(layer.endCopy(copy));
        submitted[2].pose.position.x=.02f;
        assert(!layer.beginCopy(10,submitted,copy));
        submitted[2].pose=submitted[0].pose;
        submitted[0].fov.angleUp=INFINITY;
        assert(!layer.beginCopy(10,submitted,copy));
        submitted[0].fov=v[0].fov;
        submitted[3].fov={.88f,1.f,.2f,-.2f};
        assert(!layer.beginCopy(10,submitted,copy));
        submitted[3].fov={.2f,.2f,.2f,-.2f};
        assert(!layer.beginCopy(10,submitted,copy));
        submitted[3].fov={-.2f,.2f,-.1f,.2f};
        assert(!layer.beginCopy(10,submitted,copy));
        submitted[3].fov.angleDown=NAN;
        assert(!layer.beginCopy(10,submitted,copy));
    }
}

static void aadtProjections() {
    using namespace psvrp_quad;
    for(const auto render:aadt_profile::sizes) {
        const auto p=aadt_profile::profile(render);
        for(const auto flags:{11u,27u}) {
            const auto g=geometry({render,render,p.width,p.height,1000,p.outer,1,flags});
            assert(g.render==render);
            assert(g.wide.width%8==0 && g.wide.width==g.wide.height);
            assert(std::abs(float(g.wide.width)-render*p.outer/1000.f)<=4);
            assert(g.detail.width==render/3 && g.detail.height==render/3);
            assert(g.strip().width==g.left(3)+g.detail.width && g.strip().height==g.wide.height);
            for(const auto uv:{.01f,.188f,.48394f,.87f,.99f}){
                const auto r=regionAt(uv,1-uv,render);
                assert(r.u==uv && r.v==1-uv && validRegion(r,render));
                assert(std::abs(r.x*render-std::round(r.x*render))<.001f);
                assert(std::abs(r.y*render-std::round(r.y*render))<.001f);
                assert(r.x>=0 && r.x+r.width<=1 && r.y>=0 && r.y+r.height<=1);
            }
        }
    }
    Mapping writer;
    const DWORD pid=GetCurrentProcessId();
    assert(writer.connect(pid,true));
    auto& q=*writer.data;
    q.owner=pid;
    q.video=legend;
    q.activeRender=legend.render_width;
    q.rotation[0][3]=q.rotation[1][3]=1;
    Bridge layer;
    q.signature=0x34515650; // PVQ4 lacks the per-application render size.
    assert(!layer.open(pid));
    q.signature=signature;
    assert(layer.open(pid));
    XrView views[4]{};
    XrCompositionLayerProjectionView submitted[4]{};
    for(int e=0;e<2;++e) {
        const float left=e?-1.2f:-.8f;
        views[e].fov={std::atan(left),std::atan(left+2),std::atan(1.1f),std::atan(-.9f)};
    }
    auto close=[](float a,float b){return std::abs(a-b)<.00001f;};
    auto submit=[&](XrTime time,Api api) {
        for(unsigned i=0;i<4;++i){
            submitted[i].pose=views[i].pose;
            submitted[i].fov=views[i].fov;
        }
        CopyFrame copy{};
        copy.api=api;
        copy.session=42;
        assert(layer.beginCopy(time,submitted,copy));
        assert(validProjection(q.copy,legend.render_width));
        for(int i=0;i<2;++i){
            const auto& wide=views[i].fov;
            const auto& detail=views[i+2].fov;
            const auto& rect=q.copy.region[i];
            const float l=std::tan(wide.angleLeft),r=std::tan(wide.angleRight);
            const float t=std::tan(wide.angleUp),b=std::tan(wide.angleDown);
            assert(close((std::tan(detail.angleLeft)-l)/(r-l),rect.x));
            assert(close((std::tan(detail.angleRight)-l)/(r-l),rect.x+rect.width));
            assert(close((std::tan(detail.angleUp)-t)/(b-t),rect.y));
            assert(close((std::tan(detail.angleDown)-t)/(b-t),rect.y+rect.height));
        }
        assert(layer.endCopy(copy));
        return copy;
    };
    auto sample=[&](uint64_t ns,float x){q.gaze.store({ns,GetTickCount(),{x,0,-.8f}});};
    sample(1,.6f);
    assert(layer.renderingGaze(1).ns==1);
    sample(2,-.6f);
    layer.locate(1,true,views);
    views[0].pose.position.x=.01f;
    layer.locate(1,true,views);
    assert(views[2].pose.position.x==.01f);
    auto right=submit(1,Api::vulkan);
    assert(right.gazeNs==1 && close(right.region[0].u,.775f) && close(right.region[1].u,.975f));
    assert(close(right.region[0].x,(std::round(.775f*5184)-864)/5184) && close(right.region[1].x,2.f/3));
    assert(!validProjection(right,1728)); // Still validate against the game's original grid.
    assert(close(right.region[0].v,.55f));
    for(const auto r:aadt_profile::sizes){
        const auto p=aadt_profile::profile(r);
        assert(p.snap(right.region[1].u)==p.last);
    }
    submitted[2].fov.angleLeft+=.01f;
    auto resized=right;
    assert(layer.beginCopy(1,submitted,resized));
    assert(validProjection(resized,legend.render_width) && resized.region[0].width<right.region[0].width);
    assert(layer.endCopy(resized));
    right.region[1].x=0;
    assert(!validProjection(right,legend.render_width));
    right.region[1]=regionAt(.975f,.55f,legend.render_width);
    right.region[0].v=std::numeric_limits<float>::quiet_NaN();
    assert(!validProjection(right,legend.render_width));
    layer.locate(2,true,views);
    const auto left=submit(2,Api::dx12);
    assert(left.gazeNs==2 && left.region[0].x==0 && close(left.region[0].u,.025f));
    layer.locate(3,false,views);
    const auto fixed=submit(3,Api::dx12);
    assert(!fixed.gazeNs && close(fixed.region[0].u,.4f) && close(fixed.region[1].u,.6f));
    q.gaze.store({});
    q.rotation[0][1]=std::sin(.05f);
    q.rotation[0][3]=std::cos(.05f);
    layer.locate(4,true,views);
    const auto fallback=submit(4,Api::vulkan);
    assert(!fallback.gazeNs && close(fallback.region[0].u,(.8f+std::tan(.1f))/2));
}

// Optional, runs on two real D3D11 devices without SteamVR, a network or a headset.
static void liveRecommendations() {
    using namespace psvrp_quad;
    Mapping writer;
    const DWORD pid=GetCurrentProcessId();
    assert(writer.connect(pid,true));
    auto& q=*writer.data;
    q.owner=pid;
    q.video={3120,3120,1344,2048,1000,400,1,11};
    q.activeRender=3120;
    q.rotation[0][3]=q.rotation[1][3]=1;
    q.signature=signature;
    Bridge original;
    assert(original.open(pid));
    assert(original.dimensions().strip().width==4576);
    auto publish=[&](uint32_t side){pvr1::Atomic(q.activeRender).store(side,std::memory_order_release);};
    auto checkFrame=[&](Bridge& app,uint32_t side,Api api,XrTime time) {
        XrView views[4]{};
        views[0].fov=views[1].fov={-.7f,.9f,.8f,-.9f};
        app.locate(time,false,views);
        XrCompositionLayerProjectionView submitted[4]{};
        for(unsigned i=0;i<4;++i)submitted[i].fov=views[i].fov;
        CopyFrame copy{};
        copy.api=api;
        copy.session=side;
        assert(app.beginCopy(time,submitted,copy));
        assert(q.copy.render==side && validProjection(q.copy,side));
        assert(app.endCopy(copy));
    };
    publish(5184);
    Bridge next;
    assert(next.open(pid) && next.dimensions().strip().width==7600);
    assert(next.dimensions().wide.width==2072 && next.dimensions().detail.width==1728);
    assert(original.open(pid) && original.dimensions().render==3120);
    for(const auto side:aadt_profile::sizes) {
        publish(side);
        Bridge reopened;
        assert(reopened.open(pid) && reopened.dimensions().render==side);
        assert(reopened.dimensions().detail.width==side/3);
        checkFrame(reopened,side,Api::dx12,side);
        checkFrame(original,3120,Api::vulkan,side);
        checkFrame(next,5184,Api::dx12,side);
    }
    for(const auto invalid:{0u,3136u,UINT32_MAX}) {
        publish(invalid);
        Bridge bad;
        assert(!bad.open(pid));
        assert(!applicationGeometry(geometry(q.video),invalid).wide.width);
    }
    assert(!applicationGeometry(packed,5184).wide.width);
    std::puts("Live recommendations 3120 -> 5184, all tiers, concurrent old/new applications passed");
}

static void readFences() {
    using namespace psvrp_quad;
    using Microsoft::WRL::ComPtr;
    ComPtr<ID3D11Device> driver,app;
    for(auto* device:{driver.GetAddressOf(),app.GetAddressOf()})
        assert(SUCCEEDED(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,0,nullptr,0,
                         D3D11_SDK_VERSION,device,nullptr,nullptr)));
    Mapping writer;
    const DWORD pid=GetCurrentProcessId();
    assert(writer.connect(pid,true));
    auto& q=*writer.data;
    q.owner=pid;
    q.video={1728,1728,896,1408,1000,600,1,11};
    q.activeRender=1728;
    q.rotation[0][3]=q.rotation[1][3]=1;
    ReadSignal reads;
    q.fence=reads.start(driver.Get());
    assert(q.fence);
    q.signature=signature;
    Bridge layer;
    assert(layer.open(pid));
    layer.prepareRead(app.Get());
    const auto g=layer.dimensions();
    D3D11_TEXTURE2D_DESC d{};
    d.Width=g.strip().width; d.Height=g.strip().height;
    d.MipLevels=d.ArraySize=d.SampleDesc.Count=1;
    d.Format=DXGI_FORMAT_R8G8B8A8_TYPELESS;
    d.BindFlags=D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE;
    d.MiscFlags=D3D11_RESOURCE_MISC_SHARED;
    ComPtr<ID3D11Texture2D> original,shared;
    ComPtr<IDXGIResource> dxgi;
    HANDLE handle{};
    assert(SUCCEEDED(driver->CreateTexture2D(&d,nullptr,&original)) && SUCCEEDED(original.As(&dxgi)));
    assert(SUCCEEDED(dxgi->GetSharedHandle(&handle)) &&
           SUCCEEDED(app->OpenSharedResource(handle,IID_PPV_ARGS(&shared))));
    XrView views[4]{};
    views[0].fov=views[1].fov={-.785398f,.785398f,.785398f,-.785398f};
    layer.locate(1,false,views);
    XrCompositionLayerProjectionView submitted[4]{};
    ID3D11Texture2D* images[4]{};
    for(unsigned i=0;i<4;++i){
        submitted[i].fov=views[i].fov;
        const auto s=i<2?g.wide:g.detail;
        submitted[i].subImage.imageRect={{int(g.left(i)),0},{int(s.width),int(s.height)}};
        images[i]=shared.Get();
    }
    pvr1::Atomic(q.activeRender).store(5184);
    assert(layer.publish(1,submitted,images));
    auto& frame=q.frames[0];
    assert(frame.fence==q.fence && !frame.read && validProjection(frame,g.render));
    assert(reads.mark(frame) && frame.read==1);
    assert(reads.mark(frame) && frame.read==2);
    const auto last=frame;
    assert(layer.reclaim(shared.Get()) && !frame.serial);
    // A crashed client can leave the ring full. An app without shared
    // fence support cannot evict even one such frame until the driver
    // retires its read, and must never replace an unfinished marker.
    pvr1::Atomic(q.activeRender).store(1728);
    Bridge next;
    assert(next.open(pid));
    next.locate(1,false,views);
    for(auto& pending:q.frames)pending=last;
    q.frames[0].read=3;
    assert(!next.publish(1,submitted,images));
    reads.retire(q);
    assert(q.frames[0].read==3 && !q.frames[1].read);
    assert(next.publish(1,submitted,images));
    assert(q.frames[0].read==3 && !q.frames[1].fence);
    assert(reads.mark(q.frames[0]) && q.frames[0].read==3);
    assert(layer.reclaim(shared.Get()));
    for(const auto& pending:q.frames)assert(!pending.serial);
    std::puts("D3D11 shared GPU read fence and texture reuse passed");

    // Exercise four independent swapchains with a pre-located
    // second frame. Exercise the real D3D11 handle path at the 5184 tier.
    pvr1::Atomic(q.activeRender).store(5184);
    Bridge separate;
    assert(separate.open(pid));
    separate.prepareRead(app.Get());
    ComPtr<ID3D11Texture2D> textures[4],opened[4];
    const auto sizes=separate.dimensions();
    for(unsigned i=0;i<4;++i){
        const auto size=i<2?sizes.wide:sizes.detail;
        d.Width=size.width;
        d.Height=size.height;
        ComPtr<IDXGIResource> resource;
        assert(SUCCEEDED(driver->CreateTexture2D(&d,nullptr,&textures[i])));
        assert(SUCCEEDED(textures[i].As(&resource)));
        assert(SUCCEEDED(resource->GetSharedHandle(&handle)));
        assert(SUCCEEDED(app->OpenSharedResource(handle,IID_PPV_ARGS(&opened[i]))));
        images[i]=opened[i].Get();
        auto& sub=submitted[i].subImage;
        sub.swapchain=reinterpret_cast<XrSwapchain>(images[i]);
        sub.imageRect={{0,0},{int(d.Width),int(d.Height)}};
    }
    for(int i=1;i<=90;++i){
        const float x=i%2?.4f:-.4f;
        q.gaze.store({uint64_t(i),GetTickCount(),{x,0,-.8f}});
        separate.locate(i,false,views);
        assert(separate.renderingGaze(i).ns==uint64_t(i));
        if(i==1)continue;
        for(int j=0;j<4;++j)submitted[j].fov=views[j].fov;
        for(int j=2;j<4;++j){
            submitted[j].fov.angleLeft-=x;
            submitted[j].fov.angleRight-=x;
        }
        assert(separate.publish(i-1,submitted,images));
        assert(frame.gazeNs==uint64_t(i-1) && validProjection(frame,5184));
        assert((frame.region[0].u>.5f)==(x<0) && (frame.region[1].u>.5f)==(x<0));
        assert(reads.mark(frame) && separate.reclaim(images[0]) && !frame.serial);
    }
    std::puts("D3D11 four separate textures, 89 pipelined dynamic projections passed");
}

int main(int argc,char** argv) {
    gazeSnapshots();
    combinedEye();
    quadProjections();
    submittedProjections();
    aadtProjections();
    liveRecommendations();
    if(argc==2 && !std::strcmp(argv[1],"--gpu"))readFences();
    std::puts("Quad view resolution, gaze and projection tests passed");
}
