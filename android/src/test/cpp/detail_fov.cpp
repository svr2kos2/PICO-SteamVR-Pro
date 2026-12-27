// Run with test.ps1 on Windows, or compile as C++20 with OpenXR headers.
#include "../../../cpp/geometry.hpp"
#include "../../../cpp/eye_size.hpp"
#include <cassert>
#include <limits>

namespace {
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
    p.settings.y=1.f/6;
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
    // Current IPD differs from source IPD. Include a translated head with
    // a nonzero Z component and compare to the original 6 m source plane.
    v.pose.position={1.12f-.035f,1.94f,3.3f};
    auto left=project(m,v,0,video,crop);
    const float up=1-684.f/1776;
    expect(left,(-.825f*6-.117f)/6.3f,(-.325f*6-.117f)/6.3f,
           (up*6+.06f)/6.3f,((up-.5f)*6+.06f)/6.3f);
    v.pose.position.x=1.12f+.035f;
    // The reference grid is independent of decoder size, PC supersampling and crop.
    auto right=project(m,v,1,{7680,3552,7680,7104,1.f,1.f/3},{.01f,.02f,.97f,.95f});
    expect(right,(.325f*6-.123f)/6.3f,(.825f*6-.123f)/6.3f,
           (.15f*6+.06f)/6.3f,(-.35f*6+.06f)/6.3f);
}

void clippingAndInvalid() {
    auto p=centered();
    p.fov={-.1f,.6f,.2f,-1};
    expect(p,-.1f,.25f,.2f,-.25f);
    XrFovf result{};
    p.eye.x=3;
    assert(!detailFov(p,result)); // Entirely outside current view.
    p=centered();
    p.eye.z=-6;
    assert(!detailFov(p,result));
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
    focusGrid();
    latePose();
    stereo();
    clippingAndInvalid();
    layerSizes();
    allPanelProfiles();
}
