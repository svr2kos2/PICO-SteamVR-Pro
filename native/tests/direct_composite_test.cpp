#ifdef NDEBUG
#undef NDEBUG
#endif
// Standalone D3D11 WARP test. No SteamVR, shared memory, or video encoder.
#include "direct_composite.h"
#include "alpha_probe.h"
#include <string>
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
    constexpr auto unorm=DXGI_FORMAT_R8G8B8A8_UNORM, srgb=DXGI_FORMAT_R8G8B8A8_UNORM_SRGB;
    constexpr UINT read=D3D11_BIND_SHADER_RESOURCE,draw=D3D11_BIND_RENDER_TARGET;
    DirectComposite composite;
    auto layer=[]() {
        DirectLayer l{};
        for (auto &eye:l.eye) {
            eye.bounds={0,0,1,1};
            eye.mHmdPose={{{1,0,0,0},{0,1,0,0},{0,0,1,0}}};
        }
        return l;
    };
    auto base=layer(),overlay=layer();
    StereoProjection optics{};
    optics.magic=0x31465258u;
    const uint32_t blue=0x80ff0000;
    std::vector<uint32_t> insets(64*32,0xffff0000u);
    for (int i=0;i<32;++i) std::fill_n(insets.begin()+64*i+32,32,0xffffffffu);
    for (int e=0;e<2;++e) {
        const float angle=e?-.08726646f:.08726646f;
        optics.eyes[e]={-.8f,1.2f,.9f,-1.1f,e?.032f:-.032f,0,0,0,sinf(angle/2),0,cosf(angle/2)};
        overlay.eye[e].mHmdPose={{{0,-1,0,0},{1,0,0,0},{0,0,1,0}}};
    }
    const uint32_t halfRed=0x800000ff;
    overlay.color[0]=overlay.color[1]=texture(1,1,srgb,read,&halfRed);
    pvr1::VideoConfig config{};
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
            AlphaProbe probe;
            std::vector<std::string> samples;
            auto record=[&](const char* line){ samples.emplace_back(line); };
            probe.tick(ctx.Get(),left.Get(),right.Get(),tier.color,true,1000,record);
            assert(samples.empty());
            bandSample(0,191,true);
            bandSample(1,63,true);
            // The blocking test copies above retire the diagnostic readback.
            probe.tick(ctx.Get(),left.Get(),right.Get(),tier.color,false,1010,record);
            assert(samples.size()==2);
            assert(samples[0].find("eye=L")!=std::string::npos && samples[0].find("gridPct=025,025")!=std::string::npos);
            assert(samples[1].find("eye=R")!=std::string::npos && samples[1].find("gridPct=075,075")!=std::string::npos);
            constexpr auto ten=DXGI_FORMAT_R10G10B10A2_UNORM;
            std::vector<uint32_t> pixels(144*192,0);
            std::fill(pixels.begin()+144*144,pixels.end(),0xffffffffu);
            auto clear=texture(144,192,ten,draw,pixels.data());
            std::fill(pixels.begin(),pixels.end(),0xc0000000u);
            auto opaque=texture(144,192,ten,draw,pixels.data());
            probe.tick(ctx.Get(),clear.Get(),opaque.Get(),144,true,2000,record);
            bandSample(0,191);
            probe.tick(ctx.Get(),clear.Get(),opaque.Get(),144,false,2010,record);
            assert(samples.size()==4);
            assert(samples[2].find("clear=1152 opaque=0 min=0 max=0 peak=1023")!=std::string::npos);
            assert(samples[3].find("clear=0 opaque=1152 min=1023 max=1023 peak=1023")!=std::string::npos);
            puts("AlphaProbe stereo 8/10-bit PASS");
            {
                // Opaque cubemap with a later opaque overlay on the right.
                std::vector<uint32_t> sky(128*128);
                for (unsigned y=0;y<128;y++) for (unsigned x=0;x<128;x++) {
                    const auto seed=(x+128*y)*2654435761u;
                    sky[y*128+x]=0xff000000u | (seed&0xfefefeu) | (x&1) |
                        ((y&1)<<8) | (((1^(x>>1)^(y>>1)^x^y)&1)<<16);
                }
                auto tagged=layer();
                tagged.systemOnly=true;
                auto checkSkyAndPanel=[&] {
                    tagged.color[0]=texture(128,128,srgb,read,sky.data());
                    auto panel=sky;
                    for (unsigned y=32;y<96;y++) for(unsigned x=32;x<96;x++)
                        panel[y*128+x]=0xff332255u;
                    tagged.color[1]=texture(128,128,srgb,read,panel.data());
                    check(composite.draw(ctx.Get(),{tagged},left.Get(),focus,right.Get(),Band::Coverage));
                    bandSample(0,255);
                    bandSample(1,0);
                };
                checkSkyAndPanel();
                // Even a dense floor leaves one sample per block. A later
                // solid panel must still overwrite the marker.
                for (unsigned y=0;y<128;y++) for(unsigned x=0;x<128;x++)
                    if ((x&1)!=((y>>1)&1) || (y&1)!=((x>>1)&1))
                        sky[y*128+x]=0xff123456u;
                checkSkyAndPanel();
                puts("Cubemap sky, grid and overlay PASS");
            }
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
    std::puts("DirectComposite WARP PASS (all AADT tiers, quad insets, overlay, stereo fallback)");
}
