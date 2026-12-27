// Manual, bounded OpenVR scene. Build with native/build-scene.ps1.
// Only for a running PSVRP Pro session. No driver registration or runtime setup.
#include "scene_session.h"

namespace {
using namespace scene_test;

struct Eye {
    ComPtr<ID3D11Texture2D> chart, texture;
    int cx{},cy{};
};

// Four distinct fields, common white reticle and up arrow. Use angular
// coordinates so asymmetric per-eye frusta still put the reticle straight ahead.
void makeEye(ID3D11Device* dev, IVRSystem* system, EVREye eye, Eye& dst, int width, int height) {
    float l,r,t,b;
    system->GetProjectionRaw(eye,&l,&r,&t,&b);
    require(l<0 && r>0 && t<0 && b>0,"Invalid eye frustum");
    dst.cx=static_cast<int>(width*(-l)/(r-l));
    dst.cy=static_cast<int>(height*(-t)/(b-t));
    const bool left=eye==Eye_Left;
    // DXGI_FORMAT_R8G8B8A8_UNORM packed as AABBGGRR on Win64.
    std::vector<uint32_t> pixels(width*height);
    for (int j=0;j<height;++j) for (int i=0;i<width;++i) {
        const float x=l+(r-l)*(i+.5f)/width;
        const float y=t+(b-t)*(j+.5f)/height;
        const float radius=std::sqrt(x*x+y*y);
        uint32_t color=left ? (y<0 ? 0xff3743e8 : 0xfff1722c)
                            : (y<0 ? 0xff86c617 : 0xff19aeff);
        if (radius<.255f || std::abs(y)<.008f) color=0xff301c10;
        const float ax=std::abs(x), ay=std::abs(y);
        const bool ring=std::abs(radius-.19f)<.009f;
        const bool plus=(ax<.012f && ay<.115f) || (ay<.012f && ax<.115f);
        const bool up=std::abs(y+.46f-ax)<.019f && ax<.108f;
        // One lower bar for left, two for right. Same location in each eye.
        const bool bars=std::abs(y-.4f)<.055f &&
            (left ? ax<.022f : std::abs(ax-.049f)<.019f);
        if (ring || plus || up || bars) color=0xffffffff;
        pixels[static_cast<size_t>(j)*width+i]=color;
    }
    D3D11_TEXTURE2D_DESC d{};
    d.Width=width; d.Height=height;
    d.MipLevels=d.ArraySize=d.SampleDesc.Count=1;
    d.Format=DXGI_FORMAT_R8G8B8A8_UNORM;
    d.BindFlags=D3D11_BIND_SHADER_RESOURCE|D3D11_BIND_RENDER_TARGET;
    D3D11_SUBRESOURCE_DATA data{pixels.data(),UINT(width*4),0};
    check(dev->CreateTexture2D(&d,&data,&dst.chart),"Create eye chart");
    check(dev->CreateTexture2D(&d,nullptr,&dst.texture),"Create submitted eye texture");
}

void printPose(unsigned pairs, unsigned tracked, const TrackedDevicePose_t& pose) {
    auto& m=pose.mDeviceToAbsoluteTracking.m;
    std::printf("stereo_pairs=%u valid_pairs=%u valid=%d xyz_m=(%.3f %.3f %.3f) forward=(%.3f %.3f %.3f)\n",
        pairs,tracked,int(pose.bPoseIsValid),m[0][3],m[1][3],m[2][3],-m[0][2],-m[1][2],-m[2][2]);
    std::fflush(stdout);
}

int draw(IVRSystem* system, HANDLE process, int seconds) {
    auto* compositor=VRCompositor();
    require(compositor!=nullptr,"No active compositor");
    int32_t adapterIndex=-1;
    system->GetDXGIOutputInfo(&adapterIndex);
    require(adapterIndex>=0,"SteamVR did not select a DXGI adapter");
    ComPtr<IDXGIFactory1> factory;
    ComPtr<IDXGIAdapter1> adapter;
    ComPtr<ID3D11Device> dev;
    ComPtr<ID3D11DeviceContext> ctx;
    check(CreateDXGIFactory1(IID_PPV_ARGS(&factory)),"Create DXGI factory");
    check(factory->EnumAdapters1(static_cast<UINT>(adapterIndex),&adapter),"SteamVR graphics adapter");
    check(D3D11CreateDevice(adapter.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,0,nullptr,0,
          D3D11_SDK_VERSION,&dev,nullptr,&ctx),"Create Direct3D device");

    uint32_t w=0,h=0;
    system->GetRecommendedRenderTargetSize(&w,&h);
    require(w>=64 && h>=64 && w<=pvr1::max_render_width && h<=pvr1::max_render_height,
            "Out of range SteamVR render target");
    const int width=int(w),height=int(h),marker=std::max(2,height*46/1776);
    const float radiusX=285.f*width/1920;
    const float radiusY=285.f*height/1776;
    std::printf("SteamVR render target %ux%u per eye\n",w,h);
    Eye eyes[2];
    makeEye(dev.Get(),system,Eye_Left,eyes[0],width,height);
    makeEye(dev.Get(),system,Eye_Right,eyes[1],width,height);
    D3D11_TEXTURE2D_DESC d{};
    d.Width=d.Height=marker;
    d.MipLevels=d.ArraySize=d.SampleDesc.Count=1;
    d.Format=DXGI_FORMAT_R8G8B8A8_UNORM;
    d.BindFlags=D3D11_BIND_SHADER_RESOURCE;
    std::vector<uint32_t> white(marker*marker,0xffffffff);
    D3D11_SUBRESOURCE_DATA data{white.data(),UINT(marker*4),0};
    ComPtr<ID3D11Texture2D> dot;
    check(dev->CreateTexture2D(&d,&data,&dot),"Create marker");

    std::printf("PSVRP-PRO-HMD-1, adapter %d, %d s. Left red/blue (I), right green/gold (II), clockwise marker.\n",
                adapterIndex,seconds);
    compositor->SetTrackingSpace(TrackingUniverseStanding);
    const auto start=Clock::now();
    auto report=start;
    unsigned pairs=0, valid=0;
    TrackedDevicePose_t pose{};
    while (Clock::now()-start<std::chrono::seconds(seconds)) {
        require(WaitForSingleObject(process,0)==WAIT_TIMEOUT,"PSVRP server exited");
        VREvent_t event{};
        while (system->PollNextEvent(&event,sizeof(event))) {
            if (event.eventType==VREvent_Quit) {
                system->AcknowledgeQuit_Exiting();
                printPose(pairs,valid,pose);
                return 2;
            }
        }
        const auto rc=compositor->WaitGetPoses(&pose,1,nullptr,0);
        if (rc==VRCompositorError_DoNotHaveFocus) { Sleep(10); continue; }
        require(rc==VRCompositorError_None,"WaitGetPoses failed");
        const auto now=Clock::now();
        const float angle=std::chrono::duration<float>(now-start).count()*1.57f;
        for (EVREye eye:{Eye_Left,Eye_Right}) {
            auto& e=eyes[eye];
            ctx->CopyResource(e.texture.Get(),e.chart.Get());
            const int x=std::clamp(e.cx+int(radiusX*std::sin(angle))-marker/2,0,width-marker);
            const int y=std::clamp(e.cy-int(radiusY*std::cos(angle))-marker/2,0,height-marker);
            ctx->CopySubresourceRegion(e.texture.Get(),0,UINT(x),UINT(y),0,dot.Get(),0,nullptr);
            Texture_t texture{e.texture.Get(),TextureType_DirectX,ColorSpace_Gamma};
            const auto result=compositor->Submit(eye,&texture);
            if (result!=VRCompositorError_None)
                throw std::runtime_error("Submit failed, OpenVR error "+std::to_string(result));
        }
        ctx->Flush();
        compositor->PostPresentHandoff();
        ++pairs;
        if (pose.bPoseIsValid) ++valid;
        if (now>=report) {
            printPose(pairs,valid,pose);
            report=now+std::chrono::seconds(1);
        }
    }
    printPose(pairs,valid,pose);
    require(valid>0,"No tracked stereo pair submitted");
    return 0;
}
} // namespace

int main(int argc, char** argv) try {
    constexpr auto usage="Usage: live_scene.exe --seconds 30 (1..120, active PSVRP HMD only)";
    require(argc==3 && !std::strcmp(argv[1],"--seconds"),usage);
    int seconds{};
    const auto end=argv[2]+std::strlen(argv[2]);
    const auto parsed=std::from_chars(argv[2],end,seconds);
    require(parsed.ec==std::errc{} && parsed.ptr==end && seconds>=1 && seconds<=120,usage);

    return scene_test::runScene(draw,seconds);
} catch (const std::exception& e) {
    std::fprintf(stderr,"live_scene: %s\n",e.what());
    return 1;
}
