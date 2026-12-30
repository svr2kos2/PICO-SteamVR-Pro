#ifdef NDEBUG
#undef NDEBUG
#endif
// Standalone D3D11 WARP test. No SteamVR, shared memory, or video encoder.
#include "direct_composite.h"
#include <cassert>
#include <cstdio>

using namespace pvr;

static void check(HRESULT hr) {
    if (FAILED(hr)) {
        std::fprintf(stderr,"D3D11 failure: %08lx\n",hr);
        std::abort();
    }
}

int main() {
    ComPtr<ID3D11Device> dev;
    ComPtr<ID3D11DeviceContext> ctx;
    check(D3D11CreateDevice(nullptr,D3D_DRIVER_TYPE_WARP,nullptr,0,nullptr,0,
                            D3D11_SDK_VERSION,&dev,nullptr,&ctx));
    auto texture=[&](UINT w,UINT h,DXGI_FORMAT fmt,UINT bind,const void *pixels=nullptr,UINT samples=1) {
        D3D11_TEXTURE2D_DESC d{};
        d.Width=w; d.Height=h; d.Format=fmt; d.BindFlags=bind;
        d.ArraySize=d.MipLevels=1;
        d.SampleDesc.Count=samples;
        if (!bind) {
            d.Usage=D3D11_USAGE_STAGING;
            d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
        }
        D3D11_SUBRESOURCE_DATA data{pixels,w*4,0};
        ComPtr<ID3D11Texture2D> t;
        check(dev->CreateTexture2D(&d,pixels?&data:nullptr,&t));
        return t;
    };
    constexpr UINT N=65;
    constexpr auto unorm=DXGI_FORMAT_R8G8B8A8_UNORM, srgb=DXGI_FORMAT_R8G8B8A8_UNORM_SRGB;
    constexpr UINT read=D3D11_BIND_SHADER_RESOURCE,draw=D3D11_BIND_RENDER_TARGET;
    auto target=texture(2*N,N,unorm,draw),staging=texture(2*N,N,unorm,0);
    DirectComposite composite;
    check(composite.init(dev.Get(),{},1));
    auto layer=[]() {
        DirectLayer l{};
        for (auto &eye:l.eye) {
            eye.bounds={0,0,1,1};
            eye.mHmdPose={{{1,0,0,0},{0,1,0,0},{0,0,1,0}}};
        }
        return l;
    };
    auto render=[&](const std::vector<DirectLayer> &layers) {
        check(composite.draw(ctx.Get(),layers,target.Get()));
        ctx->CopyResource(staging.Get(),target.Get());
    };
    auto expect=[&](int x,int y,int r,int g,int b,int a) {
        D3D11_MAPPED_SUBRESOURCE data{};
        check(ctx->Map(staging.Get(),0,D3D11_MAP_READ,0,&data));
        auto *p=static_cast<unsigned char*>(data.pData)+data.RowPitch*y+4*x;
        if (abs(p[0]-r)>1 || abs(p[1]-g)>1 || abs(p[2]-b)>1 || abs(p[3]-a)>1) {
            std::fprintf(stderr,"(%d,%d) got %d,%d,%d,%d expected %d,%d,%d,%d\n",
                         x,y,p[0],p[1],p[2],p[3],r,g,b,a);
            std::abort();
        }
        ctx->Unmap(staging.Get(),0);
    };

    // Stereo BGRA atlas, X split, flipped V. The game supplies background
    // RGB, never UI coverage, even if it writes opaque or undefined alpha.
    auto base=layer();
    const uint32_t atlas[]={0x00800000,0xff0000ff,0xff00ff00,0x80ffffff};
    base.color[0]=base.color[1]=texture(2,2,DXGI_FORMAT_B8G8R8A8_TYPELESS,read,atlas);
    base.eye[0].bounds={0,1,.5f,0};
    base.eye[1].bounds={.5f,1,1,0};
    render({base});
    expect(N-1,0,0,255,0,255);
    expect(N,0,255,255,255,255);
    expect(N-1,N-1,128,0,0,255);
    expect(N,N-1,0,0,255,255);

    // Same byte interpreted in linear UNORM on the left, sRGB on the right.
    // The non-SRV right texture exercises the GPU copy path.
    base=layer();
    const uint32_t grey=0x00808080;
    base.color[0]=texture(1,1,unorm,read,&grey);
    base.color[1]=texture(1,1,srgb,draw,&grey);
    render({base});
    expect(0,0,188,188,188,255);
    expect(N,0,128,128,128,255);

    // One or two half-transparent overlays cover 50% or 75% of the
    // background. Their RGB still blends over the entire game color.
    const uint32_t red=0xff0000ff,blue=0x80ff0000;
    base.color[0]=base.color[1]=texture(1,1,srgb,read,&red);
    auto overlay=layer();
    overlay.color[0]=overlay.color[1]=texture(1,1,srgb,read,&blue);
    render({base,overlay});
    expect(0,0,187,0,188,255);
    render({base,overlay,overlay});
    expect(N,0,136,0,225,255);
    auto stacked=std::vector<DirectLayer>(16,overlay);
    stacked.front()=base;
    render(stacked);
    expect(N,0,0,0,255,255);
    stacked.push_back(base);
    assert(composite.draw(ctx.Get(),stacked,target.Get())==E_INVALIDARG);
    // The overlay camera is yawed toward -X. At the reference center its
    // ray points right in layer space, and the reference right edge clips.
    uint32_t strip[16];
    for (int i=0;i<16;++i) strip[i]=i<8 ? 0xff00ff00 : 0xffffffff;
    overlay.color[0]=overlay.color[1]=texture(16,1,srgb,read,strip);
    overlay.eye[0].mHmdPose={{{.8f,0,.6f,0},{0,1,0,0},{-.6f,0,.8f,0}}};
    overlay.eye[1].mHmdPose={}; // both eyes use the one populated head pose
    render({base,overlay});
    expect(0,N/2,0,255,0,255);
    expect(N/2,N/2,255,255,255,255);
    expect(N+N/2,N/2,255,255,255,255);
    expect(2*N-1,N/2,255,0,0,255);

    // Canted optics and asymmetric tangents. A roll around the head's Z
    // axis maps a central eye ray (-sin(cant),0,-cos(cant)) differently in
    // each eye. Check the inverse mapping against its analytic projection.
    StereoProjection optics{};
    optics.magic=0x31465258u;
    for (int e=0;e<2;++e) {
        const float angle=e?-.08726646f:.08726646f;
        optics.eyes[e]={-.8f,1.2f,.9f,-1.1f,e?.032f:-.032f,0,0,0,sinf(angle/2),0,cosf(angle/2)};
        overlay.eye[e].mHmdPose={{{0,-1,0,0},{1,0,0,0},{0,0,1,0}}};
    }
    check(composite.init(dev.Get(),optics,1));
    for (int e=0;e<2;++e) {
        auto map=composite.mapping(base,overlay,e,4,1);
        auto dot=[](const float *v) { return .4f*v[0]+.45f*v[1]+v[2]; };
        const float a=e?-.08726646f:.08726646f;
        assert(fabsf(dot(map.u)/dot(map.w)-(.8f+tanf(a))*.5f)<1e-5f);
        assert(fabsf(dot(map.v)/dot(map.w)-(.9f-sinf(a)/(cosf(a)*cosf(a)))*.5f)<1e-5f);
    }
    auto ms=texture(4,4,unorm,draw,nullptr,4);
    ComPtr<ID3D11RenderTargetView> rtv;
    check(dev->CreateRenderTargetView(ms.Get(),nullptr,&rtv));
    const float clear[]={0,.5f,1,0};
    ctx->ClearRenderTargetView(rtv.Get(),clear);
    base.color[0]=base.color[1]=ms;
    render({base});
    expect(2*N-1,N/2,0,188,255,255);
    assert(composite.draw(ctx.Get(),{},target.Get())==E_INVALIDARG);
    // A linear coordinate ramp in sRGB encodes each source UV in the pixel
    // itself. Apply the independent forward mapping to every readback pixel.
    // This catches seams, crossed eye origins and an unwarped second layer.
    std::vector<uint32_t> ramp(256*256);
    for (unsigned y=0;y<256;++y) for (unsigned x=0;x<256;++x)
        ramp[y*256+x]=0xff000000u | x | (y<<8);
    auto gradient=layer();
    gradient.color[0]=gradient.color[1]=texture(256,256,srgb,read,ramp.data());
    pvr1::VideoConfig config{2560,2368,2240,1040,1000,250,3,0};
    auto verify=[&](Focus focus, bool secondLayer) {
        std::vector<DirectLayer> input{gradient};
        if (secondLayer) input.insert(input.begin(),base);
        check(composite.draw(ctx.Get(),input,target.Get(),focus));
        ctx->CopyResource(staging.Get(),target.Get());
        D3D11_MAPPED_SUBRESOURCE data{};
        check(ctx->Map(staging.Get(),0,D3D11_MAP_READ,0,&data));
        auto forward=[&](float x,float a) {
            auto smooth=[](float t,float w) {
                return t<=-w ? 0.f : t>=w ? t : (t+w)*(t+w)/(4*w);
            };
            float centre=smooth(x-a,std::min(.035f,a))
                        -smooth(x-a-.25f,std::min(.035f,.75f-a));
            return (config.outer_permille*x+(config.inner_permille-config.outer_permille)*centre)
                /(.75f*config.outer_permille+.25f*config.inner_permille);
        };
        for (UINT y=0;y<N;++y) for (UINT x=0;x<2*N;++x) {
            auto* p=static_cast<unsigned char*>(data.pData)+data.RowPitch*y+4*x;
            auto crop=focus.eye[x/N];
            const float u=forward((p[0]+.5f)/256,crop.x/3840.f);
            const float v=forward((p[1]+.5f)/256,crop.y/3552.f);
            if (std::abs(u-(x%N+.5f)/N)>.008f || std::abs(v-(y+.5f)/N)>.008f) {
                std::fprintf(stderr,"warp mismatch %u,%u -> %u,%u -> %f,%f\n",x,y,p[0],p[1],u,v);
                std::abort();
            }
        }
        ctx->Unmap(staging.Get(),0);
    };
    check(composite.init(dev.Get(),optics,1,config));
    verify({},false);
    verify({{{0,2664},{2880,0}},1},false);
    verify({{{36,2628},{2844,36}},2},true);
    verify({{{720,360},{2160,1620}},3},false);
    config={2560,2368,3520,1632,750,667,5,0};
    check(composite.init(dev.Get(),optics,1,config));
    verify({{{576,36},{0,2052}},4},false);
    config={4800,4440,5040,2328,870,410,1,0};
    check(composite.init(dev.Get(),optics,1,config));
    verify({{{36,1728},{1656,2664}},5},true);
    config={7680,7104,7680,3552,937,599,1,0};
    check(composite.init(dev.Get(),optics,1,config));
    verify({{{0,2664},{2880,0}},6},false);

    // Identical transport size, two different mappings. The ordinary profile
    // must still select the original quarter-width warp.
    config={5088,4704,4448,2056,1000,250,1,3};
    check(composite.init(dev.Get(),optics,1,config));
    verify({{{1584,1332},{1296,1332}},7},true);
    config={7680,7104,4448,2056,1000,250,1,7};
    assert(composite.init(dev.Get(),optics,1,config,true)==E_INVALIDARG);
    check(composite.init(dev.Get(),optics,1,config));
    assert(composite.draw(ctx.Get(),{gradient},target.Get())==E_INVALIDARG);
    {
        pvr1::Header h{};
        const auto fallback=composite.snapshot(h,{});
        assert(!fallback.ns && fallback.eye[0].x!=fallback.eye[1].x);
        constexpr unsigned W=2224,H=2056;
        auto packed=texture(W*2,H,unorm,draw),cpu=texture(W*2,H,unorm,0);
        auto lines=[&](unsigned n,bool horizontal) {
            std::vector<uint32_t> pixels(n);
            for (unsigned i=0;i<n;++i)
                pixels[i]=0xff000000u | ((i*255+n/2)/n) | ((i&1)?0xff00u:0u);
            return texture(horizontal?n:1,horizontal?1:n,srgb,read,pixels.data());
        };
        auto stripes=layer();
        stripes.color[0]=lines(7680,true);
        stripes.color[1]=lines(7104,false);
        // Red locates each tap on a ramp. Green alternates every source texel,
        // testing both the flat band's phase and its full sampling density.
        auto scan=[](const unsigned char* row,unsigned stride,unsigned size,unsigned k,unsigned origin) {
            const double l=k/6., w=(size-l)/(k-l), m=.125+2.*origin/k;
            auto ramp=[](double t) {
                return t<=-.015 ? 0. : t>=.015 ? t : (t+.015)*(t+.015)/.06;
            };
            for (unsigned i=0;i<size;++i) {
                const auto* pixel=row+i*stride;
                const double u=pixel[0]/255.;
                const double dense=ramp(u-m+w/2)-ramp(u-m-w/2);
                assert(std::abs((l*u+(k-l)*dense-(i+.5))/size)<.01);
                const double distance=i+.5-size/2.-l*(m-.5);
                if (std::abs(distance)<k*(w/2-.015)-1) {
                    const auto source=long(std::floor(m*k+distance));
                    assert((source&1) ? pixel[1]>245 : pixel[1]<24);
                }
            }
        };
        for (const auto& focus:{fallback,Focus{{{0,2664},{2880,0}},1},
                                Focus{{{2880,0},{0,2664}},2}}) {
            check(composite.draw(ctx.Get(),{stripes},packed.Get(),focus));
            ctx->CopyResource(cpu.Get(),packed.Get());
            D3D11_MAPPED_SUBRESOURCE data{};
            check(ctx->Map(cpu.Get(),0,D3D11_MAP_READ,0,&data));
            const auto* p=static_cast<const unsigned char*>(data.pData);
            scan(p+data.RowPitch*(H/2),4,W,7680,focus.eye[0].x);
            scan(p+4*(W+W/2),data.RowPitch,H,7104,focus.eye[1].y);
            ctx->Unmap(cpu.Get(),0);
        }
    }

    // Maximum stereo atlas width. The first and last texel must not pull in
    // the other eye, even with the uniform supersampling filter enabled.
    config={7680,7104,7680,3552,1000,1000,1,0};
    check(composite.init(dev.Get(),optics,1,config));
    std::vector<uint32_t> wide(15360,0xff0000ff);
    std::fill(wide.begin()+7680,wide.end(),0xff00ff00);
    base=layer();
    base.eye[0].bounds={0,0,.5f,1};
    base.eye[1].bounds={.5f,0,1,1};
    base.color[0]=base.color[1]=texture(15360,1,srgb,read,wide.data());
    render({base});
    expect(N-1,N/2,255,0,0,255);
    expect(N,N/2,0,255,0,255);
    // The same stereo sources can switch to an inset and back. A transparent
    // system overlay must blend *above* the inserted detail in both layouts.
    config={960,888,720,336,750,250,1,0};
    check(composite.init(dev.Get(),optics,1,config,true));
    std::vector<uint32_t> insets(64*32,0xffff0000u);
    for (int i=0;i<32;++i) std::fill_n(insets.begin()+64*i+32,32,0xffffffffu);
    base.detail[0]=base.detail[1]=texture(64,32,srgb,read,insets.data());
    base.detailWidth=base.detailHeight=32;
    base.detailX[1]=32;
    base.quad=true;
    render({base});
    expect(N/2,N/2,0,0,255,255);
    expect(N+N/2,N/2,255,255,255,255);
    expect(0,0,255,0,0,255);
    expect(2*N-1,0,0,255,0,255);
    // Legacy Atlas keeps the encoder centred, but displays the submitted
    // left and right images at opposite edges, at independent scales.
    auto submitted=base;
    submitted.appProjection=true;
    for(int e=0;e<2;++e) {
        auto& rect=submitted.detailUV[e];
        rect[0]=e?-.1f:.8f;
        rect[1]=.3f;
        rect[2]=e?.24f:.3f;
        rect[3]=.4f;
    }
    render({submitted});
    expect(N/2,N/2,255,0,0,255);
    expect(N+N/2,N/2,0,255,0,255);
    expect(N-1,N/2,0,0,255,255);
    expect(N,N/2,255,255,255,255);
    overlay=layer();
    const uint32_t halfRed=0x800000ff;
    overlay.color[0]=overlay.color[1]=texture(1,1,srgb,read,&halfRed);
    render({base,overlay});
    expect(N/2,N/2,188,0,187,255);
    expect(N+N/2,N/2,255,187,187,255);
    base.quad=false;
    render({base});
    expect(N/2,N/2,255,0,0,255);
    expect(N+N/2,N/2,0,255,0,255);

    // Four separate linear FP16 swapchains. Read back the encoder's SDR
    // surface to catch a missing or double sRGB conversion in either path.
    auto fp16=[&](float r,float g,float b) {
        auto t=texture(4,4,DXGI_FORMAT_R16G16B16A16_FLOAT,read|draw);
        ComPtr<ID3D11RenderTargetView> view;
        check(dev->CreateRenderTargetView(t.Get(),nullptr,&view));
        const float color[]{r,g,b,0};
        ctx->ClearRenderTargetView(view.Get(),color);
        return t;
    };
    base=layer();
    base.color[0]=fp16(.5f,.25f,0);
    base.color[1]=fp16(0,.125f,.5f);
    base.detail[0]=fp16(.25f,0,.5f);
    base.detail[1]=fp16(-.25f,1.5f,.125f);
    base.detailWidth=base.detailHeight=4;
    base.quad=true;
    render({base});
    expect(0,0,188,137,0,255);
    expect(2*N-1,0,0,99,188,255);
    expect(N/2,N/2,137,0,188,255);
    expect(N+N/2,N/2,0,255,99,255);
    // Blend the half-red overlay in linear space before clamping to SDR.
    render({base,overlay});
    expect(N+N/2,N/2,165,224,71,255);
    for (const auto r:aadt_profile::sizes) {
        const auto tier=aadt_profile::profile(r);
        config={r,r,tier.width,tier.height,1000,tier.outer,1,11};
        check(composite.init(dev.Get(),optics,1,config,r==aadt_profile::sizes[0]));
        auto left=texture(tier.width,tier.height,unorm,draw),right=texture(tier.width,tier.height,unorm,draw);
        auto cpu=texture(tier.width,tier.height,unorm,0);
        base=layer();
        std::vector<uint32_t> bars(r);
        for (unsigned i=0;i<r;++i) bars[i]=(i&1)?0xff0000ffu:0xff000000u;
        base.color[0]=texture(r,1,srgb,read,bars.data());
        for (unsigned i=0;i<r;++i) bars[i]=(i&1)?0xff00ff00u:0xff000000u;
        base.color[1]=texture(1,r,srgb,read,bars.data());
        const auto mid=tier.snap(.5f);
        const Focus focus{{{mid,mid},{mid,mid+5*tier.step}},1};
        assert(composite.draw(ctx.Get(),{base},left.Get(),focus)==E_INVALIDARG);
        assert(composite.draw(ctx.Get(),{base},left.Get(),{},right.Get())==E_INVALIDARG);
        check(composite.draw(ctx.Get(),{base},left.Get(),focus,right.Get()));
        // Distinct axes, channels and offsets. The two independent eyes must
        // each preserve alternating one-pixel bars in the flat centre.
        for (int e=0;e<2;++e) {
            ctx->CopyResource(cpu.Get(),e?right.Get():left.Get());
            D3D11_MAPPED_SUBRESOURCE data{};
            check(ctx->Map(cpu.Get(),0,D3D11_MAP_READ,0,&data));
            const int center=e?focus.eye[1].y:focus.eye[0].x;
            const int shift=r<3000 ? -(int(r)+8*center)/20 : (int(r)-72*center)/120;
            const int radius=std::min(96,int(r)/32), half=tier.color/2;
            for (int i=center-radius;i<center+radius;++i) {
                const int q=i+shift;
                auto* p=static_cast<uint8_t*>(data.pData)+data.RowPitch*(e?q:half)+4*(e?half:q);
                assert(p[!e]==0 && p[2]==0 && p[3]==255);
                assert((i&1)?p[e]>245:p[e]<24);
            }
            ctx->Unmap(cpu.Get(),0);
        }
        if (r==aadt_profile::sizes[0]) {
            // The game colour and inverse UI coverage use the same eyes.
            // Check accumulation, per-eye independence and clearing a reused slot.
            const uint32_t transparent=0;
            auto panel=layer();
            panel.color[0]=texture(1,1,srgb,read,&blue);
            panel.color[1]=texture(1,1,srgb,read,&transparent);
            using Band=DirectComposite::Band;
            auto bandSample=[&](int e,int expected,bool checkColor=false) {
                ctx->CopyResource(cpu.Get(),e?right.Get():left.Get());
                D3D11_MAPPED_SUBRESOURCE data{};
                check(ctx->Map(cpu.Get(),0,D3D11_MAP_READ,0,&data));
                auto* sample=static_cast<unsigned char*>(data.pData)+
                    data.RowPitch*(tier.color+tier.color/6)+4*(tier.color/2);
                for (int k=0;k<3;++k) assert(abs(int(sample[k])-expected)<=1);
                assert(sample[3]==255);
                if (checkColor) {
                    auto* pixel=static_cast<unsigned char*>(data.pData)+
                        data.RowPitch*(tier.color/2)+4*(tier.color/2);
                    assert(pixel[e]==255 && pixel[!e]==0 && pixel[2]==0 && pixel[3]==255);
                }
                ctx->Unmap(cpu.Get(),0);
            };
            // A standalone system atlas provides coverage but its colour must
            // not be multiplied by alpha. Reuse the same slot across changes.
            const uint32_t menuAtlas[]={0x400000ffu,0xc000ff00u};
            auto menu=layer();
            menu.color[0]=menu.color[1]=texture(2,1,srgb,read,menuAtlas);
            menu.eye[0].bounds={0,0,.5f,1};
            menu.eye[1].bounds={.5f,0,1,1};
            menu.systemOnly=true;
            assert(DirectComposite::selectBand({menu},true,false)==Band::Coverage);
            check(composite.draw(ctx.Get(),{menu},left.Get(),focus,right.Get(),Band::Coverage));
            bandSample(0,191,true);
            bandSample(1,63,true);
            assert(DirectComposite::selectBand({menu},false,true)==Band::White);
            check(composite.draw(ctx.Get(),{menu},left.Get(),focus,right.Get(),Band::White));
            bandSample(0,255,true);
            bandSample(1,255,true);
            // The same texture as a game must never protect the background,
            // even on an explicit coverage pass or with a stale system flag
            // on layer zero of a multi-layer frame.
            auto game=menu;
            game.systemOnly=false;
            assert(DirectComposite::selectBand({game},true,false)==Band::Skip);
            assert(DirectComposite::selectBand({game},true,true)==Band::White);
            check(composite.draw(ctx.Get(),{game},left.Get(),focus,right.Get(),Band::Coverage));
            bandSample(0,255,true);
            bandSample(1,255,true);
            assert(DirectComposite::selectBand({menu,panel},true,false)==Band::Coverage);
            check(composite.draw(ctx.Get(),{menu,panel},left.Get(),focus,right.Get(),Band::Coverage));
            bandSample(0,127);
            bandSample(1,255);
            check(composite.draw(ctx.Get(),{base,panel},left.Get(),focus,right.Get(),Band::Coverage));
            bandSample(0,127);
            bandSample(1,255);
            check(composite.draw(ctx.Get(),{base,panel,panel},left.Get(),focus,right.Get(),Band::Coverage));
            bandSample(0,63);
            bandSample(1,255);
            check(composite.draw(ctx.Get(),{base,panel},left.Get(),focus,right.Get(),Band::White));
            bandSample(0,255);
            bandSample(1,255);

            // The two submitted insets lie further out than the legal AADT
            // centres. Sampling them around the snapped centres would paint
            // over the wide-view checks at 19/32 and 13/32 respectively.
            const Focus edge{{{tier.last,mid},{tier.first,mid}},2};
            auto quad=game;
            quad.quad=true;
            quad.detail[0]=quad.detail[1]=texture(64,32,srgb,read,insets.data());
            quad.detailWidth=quad.detailHeight=32;
            quad.detailX[1]=32;
            for (int e=0;e<2;++e) {
                auto& rect=quad.detailUV[e];
                rect[0]=(e?6.f:26.f)/32-1.f/6;
                rect[1]=rect[2]=rect[3]=1.f/3;
            }
            auto sample=[&](int e,int knot,int red,int green,int blue) {
                ctx->CopyResource(cpu.Get(),e?right.Get():left.Get());
                D3D11_MAPPED_SUBRESOURCE data{};
                check(ctx->Map(cpu.Get(),0,D3D11_MAP_READ,0,&data));
                const auto x=unsigned(aadt::pixel(tier,knot-1,edge.eye[e].x));
                const auto y=unsigned(aadt::pixel(tier,15,mid));
                auto* p=static_cast<uint8_t*>(data.pData)+data.RowPitch*y+4*x;
                assert(abs(p[0]-red)<=1 && abs(p[1]-green)<=1 && abs(p[2]-blue)<=1 && p[3]==255);
                ctx->Unmap(cpu.Get(),0);
            };
            check(composite.draw(ctx.Get(),{quad},left.Get(),edge,right.Get()));
            sample(0,26,0,0,255);
            sample(1,6,255,255,255);
            sample(0,19,255,0,0);
            sample(1,13,0,255,0);
            // DCS translates a fixed angular span. At the outer edge the
            // projected texture may extend beyond the wide image. Clamping
            // it into the eye would cover the two inner wide-view samples.
            auto shifted=quad;
            shifted.detailUV[0][0]=.71f;
            shifted.detailUV[1][0]=-.21f;
            shifted.detailUV[0][2]=shifted.detailUV[1][2]=.5f;
            assert(composite.draw(ctx.Get(),{shifted},left.Get(),edge,right.Get())==E_INVALIDARG);
            shifted.appProjection=true;
            check(composite.draw(ctx.Get(),{shifted},left.Get(),edge,right.Get()));
            sample(0,26,0,0,255);
            sample(1,6,255,255,255);
            sample(0,19,255,0,0);
            sample(1,13,0,255,0);
            shifted.detailUV[0][0]=1.f;
            assert(composite.draw(ctx.Get(),{shifted},left.Get(),edge,right.Get())==E_INVALIDARG);
            // The same bytes in a BGRA strip must produce red instead of blue.
            auto bgra=quad;
            bgra.detail[0]=bgra.detail[1]=texture(64,32,DXGI_FORMAT_B8G8R8A8_TYPELESS,read,insets.data());
            check(composite.draw(ctx.Get(),{bgra},left.Get(),edge,right.Get()));
            sample(0,26,255,0,0);
            sample(1,6,255,255,255);
            // Alpha in the detail texture belongs to the game. Only the
            // overlaid system layer contributes to inverse UI coverage.
            check(composite.draw(ctx.Get(),{quad,overlay},left.Get(),edge,right.Get(),Band::Coverage));
            sample(0,26,188,0,187);
            sample(1,6,255,187,187);
            bandSample(0,127);
            bandSample(1,127);
            check(composite.draw(ctx.Get(),{quad,overlay,panel},left.Get(),edge,right.Get(),Band::Coverage));
            sample(0,26,137,0,225);
            sample(1,6,255,187,187);
            bandSample(0,63);
            bandSample(1,127);
            check(composite.draw(ctx.Get(),{game},left.Get(),edge,right.Get(),Band::White));
            sample(0,26,255,0,0);
            sample(1,6,0,255,0);
            bandSample(0,255);
            bandSample(1,255);

            // Alternating one-pixel lines in an off-centre inset must stay
            // sharp even though its centre differs from the VID4 lattice.
            const auto size=r/3;
            const auto start=unsigned(std::round(.47f*r))-size/2;
            std::vector<uint32_t> lines(size*size);
            for (unsigned i=0;i<lines.size();++i) lines[i]=(i&1)?0xffffffff:0xff000000;
            quad.detail[0]=quad.detail[1]=texture(size,size,srgb,read,lines.data());
            quad.detailWidth=quad.detailHeight=size;
            quad.detailX[1]=0;
            for (int e=0;e<2;++e) {
                quad.detailUV[e][0]=float(start)/r;
                quad.focusUV[e][0]=.47f;
                quad.focusUV[e][1]=.5f;
            }
            const auto aligned=quad.renderedFocus(tier);
            check(composite.draw(ctx.Get(),{quad},left.Get(),aligned,right.Get()));
            ctx->CopyResource(cpu.Get(),left.Get());
            D3D11_MAPPED_SUBRESOURCE data{};
            check(ctx->Map(cpu.Get(),0,D3D11_MAP_READ,0,&data));
            const auto shift=(r+8*aligned.eye[0].x)/20;
            const auto* row=static_cast<uint8_t*>(data.pData)+data.RowPitch*(tier.color/2);
            for (unsigned i=size/2-64;i<size/2+64;++i) {
                const auto value=row[4*(start+i-shift)];
                assert((i&1)?value>245:value<24);
            }
            ctx->Unmap(cpu.Get(),0);
        }
    }
    std::puts("DirectComposite WARP PASS (uniform, supersampling, gaze warp, narrow and all AADT tiers, quad insets, FP16, overlay, stereo fallback)");
}
