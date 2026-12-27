// Bounded, opt-in D3D11 experiment. NVAPI runs only on this scene's own device.
#include "scene_session.h"
#include "vrs_rates.h"
#include "vrs_scene.h"

namespace {
using namespace scene_test;

struct Graphics {
    ComPtr<ID3D11Device> dev;
    ComPtr<ID3D11DeviceContext> ctx;

    explicit Graphics(int index=-1) {
        ComPtr<IDXGIFactory1> factory;
        ComPtr<IDXGIAdapter1> adapter;
        check(CreateDXGIFactory1(IID_PPV_ARGS(&factory)),"DXGI factory");
        DXGI_ADAPTER_DESC1 info{};
        for (unsigned i=0;;++i) {
            check(factory->EnumAdapters1(i,adapter.ReleaseAndGetAddressOf()),"No matching GPU");
            check(adapter->GetDesc1(&info),"GPU info");
            if (index>=0 ? i==unsigned(index) : info.VendorId==0x10de) break;
        }
        require(info.VendorId==0x10de,"PSVRP is not using an NVIDIA GPU");
        check(D3D11CreateDevice(adapter.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,0,nullptr,0,
              D3D11_SDK_VERSION,&dev,nullptr,&ctx),"D3D11CreateDevice");
        std::printf("adapter=%ls\n",info.Description);
    }
};

struct Stereo {
    struct Eye {
        float l=-1,r=1,t=-.925f,b=.925f;
        ComPtr<ID3D11Texture2D> texture;
        ComPtr<ID3D11RenderTargetView> target;
    } eyes[2];
    vrs::Scene chart;
    vrs::Rates rates;
    ID3D11DeviceContext* ctx;

    Stereo(const Graphics& gpu,unsigned w,unsigned h,IVRSystem* system=nullptr):ctx(gpu.ctx.Get()) {
        auto* dev=gpu.dev.Get();
        chart.init(dev,w,h);
        rates.init(dev,w,h);
        D3D11_TEXTURE2D_DESC d{};
        d.Width=w; d.Height=h;
        d.MipLevels=d.ArraySize=d.SampleDesc.Count=1;
        d.Format=DXGI_FORMAT_R8G8B8A8_UNORM;
        d.BindFlags=D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE;
        for (EVREye i:{Eye_Left,Eye_Right}) {
            auto& e=eyes[i];
            if (system) system->GetProjectionRaw(i,&e.l,&e.r,&e.t,&e.b);
            require(e.l<0 && e.r>0 && e.t<0 && e.b>0,"Invalid projection");
            check(dev->CreateTexture2D(&d,nullptr,&e.texture),"Eye texture");
            check(dev->CreateRenderTargetView(e.texture.Get(),nullptr,&e.target),"Eye RTV");
        }
    }

    void render(const vrs::Gaze& gaze,float time,bool active) {
        for (unsigned i=0;i<2;++i) {
            // Reset both NVAPI states between eyes. Swapping only the view
            // left the second draw using the first map on driver 621.01.
            if (active) {
                rates.update(ctx,i,gaze.eye[i]);
                rates.bind(ctx,i);
                rates.enable(ctx);
            }
            auto& e=eyes[i];
            chart.draw(ctx,e.target.Get(),e.l,e.r,e.t,e.b,time);
            if (active) rates.disable(ctx);
        }
    }
};

// Check actual GPU pixels, including changing the gaze and restoring 1x1.
void verify(const Graphics& gpu,unsigned w,unsigned h) {
    Stereo scene(gpu,w,h);
    auto* ctx=gpu.ctx.Get();
    D3D11_TEXTURE2D_DESC d{};
    scene.eyes[0].texture->GetDesc(&d);
    d.BindFlags=0;
    d.Usage=D3D11_USAGE_STAGING;
    d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
    ComPtr<ID3D11Texture2D> staging;
    check(gpu.dev->CreateTexture2D(&d,nullptr,&staging),"Pixel readback texture");
    auto read=[&](unsigned eye) {
        std::vector<uint32_t> pixels(w*h);
        ctx->CopyResource(staging.Get(),scene.eyes[eye].texture.Get());
        D3D11_MAPPED_SUBRESOURCE mapped{};
        check(ctx->Map(staging.Get(),0,D3D11_MAP_READ,0,&mapped),"Map pixels");
        for (unsigned y=0;y<h;++y)
            std::memcpy(pixels.data()+y*w,static_cast<uint8_t*>(mapped.pData)+y*mapped.RowPitch,w*4);
        ctx->Unmap(staging.Get(),0);
        return pixels;
    };
    scene.render({},0,false);
    const auto full=read(0);
    require(full[h/2*w+w/2]!=full[0] && (full[0]>>24)==255,"Missing fullscreen test pattern");
    vrs::Gaze gaze{};
    for (float u:{.375f,0.f,.75f}) {
        gaze.eye[0]={u,.75f-u};
        gaze.eye[1]={.75f-u,u};
        scene.render(gaze,0,true);
        for (unsigned i=0;i<2;++i) {
            auto pixels=read(i);
            auto o=gaze.eye[i];
            unsigned lost=0,changed=0,flat=0,blocks=0,bandErrors=0;
            for (unsigned y=0;y<h;++y) for (unsigned x=0;x<w;++x) {
                unsigned j=y*w+x;
                float dx=std::abs((x+.5f)/w-o.x-.125f),dy=std::abs((y+.5f)/h-o.y-.125f);
                if (dx<.125f && dy<.125f) lost+=pixels[j]!=full[j];
                if (dx<.125f && dy>.2f && !(y&1)) bandErrors+=pixels[j]!=pixels[j+w];
                if (dy<.125f && dx>.2f && !(x&1)) bandErrors+=pixels[j]!=pixels[j+1];
                if (dx>.2f && dy>.2f) {
                    changed+=pixels[j]!=full[j];
                    if ((x|y)&1) continue;
                    ++blocks;
                    flat+=pixels[j]==pixels[j+1] && pixels[j]==pixels[j+w] && pixels[j]==pixels[j+w+1];
                }
            }
            std::printf("verify %ux%u eye=%u origin=(%.3f,%.3f) focus_diff=%u band_errors=%u "
                        "outer_diff=%u flat_2x2=%u/%u\n",w,h,i,o.x,o.y,lost,bandErrors,changed,flat,blocks);
            require(!lost && !bandErrors && changed>w*h/20 && blocks && flat>blocks*.99,
                    "VRS pixel check failed");
        }
    }
    scene.render({},0,false);
    require(read(0)==full && read(1)==full,"VRS leaked into baseline");
}

struct Stopwatch {
    ComPtr<ID3D11Query> disjoint,stamp[3];
    ID3D11DeviceContext* ctx;

    explicit Stopwatch(const Graphics& gpu):ctx(gpu.ctx.Get()) {
        D3D11_QUERY_DESC desc{D3D11_QUERY_TIMESTAMP_DISJOINT,0};
        check(gpu.dev->CreateQuery(&desc,&disjoint),"Disjoint query");
        desc.Query=D3D11_QUERY_TIMESTAMP;
        for (auto& q:stamp) check(gpu.dev->CreateQuery(&desc,&q),"Timestamp query");
    }
    template<class T> void result(ID3D11Query* q,T& value) {
        auto deadline=Clock::now()+std::chrono::seconds(5);
        HRESULT hr;
        while ((hr=ctx->GetData(q,&value,sizeof(T),0))==S_FALSE) {
            require(Clock::now()<deadline,"GPU timing timeout");
            SwitchToThread();
        }
        check(hr,"GPU timing failed");
    }
    // Match scene time and gaze in both samples. Reverse order every pair.
    bool measure(Stereo& scene,const vrs::Gaze& gaze,unsigned n,double& full,double& vrs) {
        ctx->Begin(disjoint.Get());
        ctx->End(stamp[0].Get());
        scene.render(gaze,n/90.f,(n&1)!=0);
        ctx->End(stamp[1].Get());
        scene.render(gaze,n/90.f,(n&1)==0);
        ctx->End(stamp[2].Get());
        ctx->End(disjoint.Get());
        D3D11_QUERY_DATA_TIMESTAMP_DISJOINT info{};
        result(disjoint.Get(),info);
        if (info.Disjoint || !info.Frequency) return false;
        UINT64 t[3]{};
        for (int i=0;i<3;++i) result(stamp[i].Get(),t[i]);
        if (t[0]>=t[1] || t[1]>=t[2]) return false;
        full=1000.*(t[1]-t[0])/info.Frequency;
        vrs=1000.*(t[2]-t[1])/info.Frequency;
        if (n&1) std::swap(full,vrs);
        return true;
    }
};

void benchmark(const Graphics& gpu,unsigned w,unsigned h) {
    Stereo scene(gpu,w,h);
    Stopwatch timer(gpu);
    std::vector<double> baseline,active;
    for (unsigned n=0;n<128;++n) {
        vrs::Gaze gaze{};
        for (auto& o:gaze.eye) o={.375f+.21f*std::sin(n*.13f),.375f+.18f*std::cos(n*.09f)};
        double a,b;
        if (timer.measure(scene,gaze,n,a,b) && n>=32) {
            baseline.push_back(a);
            active.push_back(b);
        }
    }
    auto quantile=[](auto& v,size_t p) { return v[(v.size()-1)*p/100]; };
    require(active.size()>=80,"Insufficient valid GPU timestamps");
    std::sort(baseline.begin(),baseline.end());
    std::sort(active.begin(),active.end());
    const double a=quantile(baseline,50),b=quantile(active,50);
    std::printf("eye=%ux%u pairs=%zu stereo_gpu_ms full_p50=%.3f vrs_p50=%.3f saving=%.1f%% "
                "full_p95=%.3f vrs_p95=%.3f\n",w,h,active.size(),a,b,100*(1-b/a),
                quantile(baseline,95),quantile(active,95));
}

int live(IVRSystem* system,HANDLE process,int seconds) {
    auto* compositor=VRCompositor();
    require(compositor!=nullptr,"No active compositor");
    vrs::GazeReader reader(GetProcessId(process));
    require(reader.video().eyeTracking(),"Enable PSVRP eye tracking first");
    int32_t adapter=-1;
    system->GetDXGIOutputInfo(&adapter);
    require(adapter>=0,"No SteamVR adapter");
    Graphics gpu(adapter);
    unsigned w=0,h=0;
    system->GetRecommendedRenderTargetSize(&w,&h);
    require(w>=64 && h>=64 && w<=pvr1::max_render_width && h<=pvr1::max_render_height,
            "Out of range SteamVR eye size");
    Stereo scene(gpu,w,h,system);
    std::printf("VRS live eye=%ux%u atlas=%ux%u\n",w,h,reader.video().video_width,reader.video().video_height);
    const auto start=Clock::now();
    auto next=start;
    unsigned pairs=0,valid=0,changes=0,offAxis=0,tracked=0;
    vrs::Gaze prev{};
    auto report=[&] {
        std::printf("pairs=%u tracked=%u gaze=%u fallback=%u changes=%u off_axis=%u\n",
                    pairs,tracked,valid,pairs-valid,changes,offAxis);
        std::fflush(stdout);
    };
    while (Clock::now()-start<std::chrono::seconds(seconds)) {
        require(WaitForSingleObject(process,0)==WAIT_TIMEOUT,"PSVRP server exited");
        VREvent_t event{};
        while (system->PollNextEvent(&event,sizeof(event))) {
            if (event.eventType==VREvent_Quit) {
                system->AcknowledgeQuit_Exiting();
                report();
                return 2;
            }
        }
        TrackedDevicePose_t pose{};
        auto rc=compositor->WaitGetPoses(&pose,1,nullptr,0);
        if (rc==VRCompositorError_DoNotHaveFocus) { Sleep(10); continue; }
        require(rc==VRCompositorError_None,"WaitGetPoses failed");
        auto now=Clock::now();
        auto gaze=reader.read();
        scene.render(gaze,std::chrono::duration<float>(now-start).count(),true);
        for (EVREye i:{Eye_Left,Eye_Right}) {
            Texture_t texture{scene.eyes[i].texture.Get(),TextureType_DirectX,ColorSpace_Gamma};
            auto result=compositor->Submit(i,&texture);
            require(result==VRCompositorError_None,"SteamVR Submit failed");
        }
        gpu.ctx->Flush();
        compositor->PostPresentHandoff();
        ++pairs;
        tracked+=pose.bPoseIsValid;
        valid+=gaze.valid;
        if (gaze.valid) {
            auto o=gaze.eye[0],p=prev.eye[0];
            changes+=prev.valid && (o.x!=p.x || o.y!=p.y);
            offAxis+=std::abs(o.x-.375f)>.08f || std::abs(o.y-.375f)>.08f;
        }
        prev=gaze;
        if (now>=next) { report(); next=now+std::chrono::seconds(1); }
    }
    report();
    require(tracked>0,"No tracked stereo pair");
    return 0;
}
} // namespace

int main(int argc,char** argv) try {
    constexpr auto usage="Usage: vrs_bench.exe --bench | --seconds 1..120 (active PSVRP session)";
    if (argc==2 && !std::strcmp(argv[1],"--bench")) {
        vrs::Library lib;
        Graphics gpu;
        verify(gpu,1032,952); // partial edge tiles
        verify(gpu,5760,5328);
        benchmark(gpu,3840,3552);
        benchmark(gpu,5760,5328);
        return 0;
    }
    require(argc==3 && !std::strcmp(argv[1],"--seconds"),usage);
    int seconds{};
    const auto end=argv[2]+std::strlen(argv[2]);
    const auto parsed=std::from_chars(argv[2],end,seconds);
    require(parsed.ec==std::errc{} && parsed.ptr==end && seconds>=1 && seconds<=120,usage);
    vrs::Library lib;
    return scene_test::runScene(live,seconds);
} catch (const std::exception& e) {
    std::fprintf(stderr,"vrs_bench: %s\n",e.what());
    return 1;
}
