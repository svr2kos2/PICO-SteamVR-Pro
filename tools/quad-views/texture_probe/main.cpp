#include "backend.h"
#include "reader.h"
#include "timing_client.h"
#include "probe_projection.h"
#include <algorithm>
#include <array>
#include <bit>
#include <cmath>
#include <cstring>
#include <map>

using namespace texture_probe;
namespace {
constexpr auto stereo=XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO;
constexpr auto quad=XR_VIEW_CONFIGURATION_TYPE_PRIMARY_QUAD_VARJO;
constexpr unsigned rounds=30;

void check(XrResult r,const char* where) {
    if (XR_FAILED(r) || r==XR_TIMEOUT_EXPIRED) {
        std::fprintf(stderr,"%s result=%d\n",where,int(r));
        throw std::runtime_error(where);
    }
}

struct Measurement {
    bool packed{},fullRect{};
    std::map<std::pair<unsigned,unsigned>,unsigned> mapping;
    unsigned hits[4]{},previous[4]{},intact{},errors{},sets{};
    static unsigned marker(unsigned frame,unsigned i) {
        return ((40+50*i)<<16) | ((20+7*frame)<<8) | (200-3*frame-i);
    }
    void inspect(unsigned frame,const uint32_t (&indices)[4],const std::vector<Pixels>& pixels) {
        sets=unsigned(pixels.size()/3);
        std::printf("frame=%u",frame);
        Pixels last{};
        for (unsigned i=0;i<4;++i) {
            const auto chain=packed?0:i;
            // By now the preceding frame has been submitted. Look for its
            // colors too, to tell a late copy from a completely missing image.
            if (frame) {
                last[i]=0xff000000u|marker(frame-1,i);
                previous[i]+=std::any_of(pixels.begin(),pixels.end(),[&](auto& p){
                    // SteamVR may return the right eye as its own cropped
                    // texture. Its sample is then in p[0], not p[1].
                    return std::find(p.begin(),p.end(),last[i])!=p.end();
                });
            }
            auto matches=[&](auto& p){return p[packed?i:0]==(0xff000000u|marker(frame,i));};
            auto it=std::find_if(pixels.begin(),pixels.end(),matches);
            std::printf(" %u[%u]=",i,indices[chain]);
            if (it==pixels.end()) { std::printf("-"); continue; }
            if (std::count_if(pixels.begin(),pixels.end(),matches)!=1) {
                std::printf("ambiguous");
                ++errors;
                continue;
            }
            unsigned slot=unsigned(it-pixels.begin());
            std::printf("%u.%u",slot/3,slot%3);
            ++hits[i];
            auto [entry,added]=mapping.emplace(std::pair{chain,indices[chain]},slot);
            if (entry->second!=slot) ++errors;
            if (added) for (auto& [key,other]:mapping)
                if (key!=entry->first && slot==other) ++errors;
        }
        if (packed && frame && std::find(pixels.begin(),pixels.end(),last)!=pixels.end()) ++intact;
        if (frame<=2) for (const auto& p:pixels)
            for (unsigned i=0;i<(packed?4u:1u);++i) std::printf(" %08x",p[i]);
        std::puts("");
    }
    bool report(const char* api,unsigned frames) {
        unsigned same=0;
        for (auto& [key,slot]:mapping)
            same+=key.first==slot/3 && key.second==slot%3;
        bool direct=frames==rounds && sets==(packed?1u:4u) && !errors && mapping.size()==sets*3;
        for (auto n:hits) direct=direct && n==rounds;
        std::printf("result api=%s packed=%d fullRect=%d frames=%u sets=%u beforeRelease=%u,%u,%u,%u "
                    "previous=%u,%u,%u,%u intactPacked=%u observed=%zu sameOrder=%u errors=%u direct=%s\n",
                    api,int(packed),int(fullRect),frames,sets,hits[0],hits[1],hits[2],hits[3],
                    previous[0],previous[1],previous[2],previous[3],intact,
                    mapping.size(),same,errors,direct?"yes":"no");
        // A delayed transfer is a valid measurement, not a test failure.
        return frames==rounds && !errors && (direct ||
            (previous[0]>=rounds-2 && previous[1]>=rounds-2 && (!fullRect || intact>=rounds-2)));
    }
};
}

int main(int argc,char** argv) try {
    const bool submittedFov=argc>4 && !std::strcmp(argv[argc-1],"--submitted-fov");
    if(submittedFov)--argc;
    const bool float16=argc>4 && !std::strcmp(argv[argc-1],"--float16");
    if(float16)--argc;
    const bool fullRect=argc==5 && !std::strcmp(argv[4],"--full-rect");
    const bool packed=fullRect || (argc==5 && !std::strcmp(argv[4],"--packed"));
    if (argc!=4 && !packed) throw std::runtime_error("usage: texture_probe loader.dll server_pid d3d11|d3d12|vulkan [--packed|--full-rect] [--float16] [--submitted-fov]");
    std::setvbuf(stdout,nullptr,_IONBF,0);
    const char* api=argv[3];
    const bool measuring=timing::enabled();
    wchar_t flag[2]{};
    const bool integration=GetEnvironmentVariableW(L"PSVRP_QUAD_INTEGRATION",flag,2)==1 && flag[0]==L'1';
    const auto config=integration?quad:stereo;
    const unsigned viewCount=integration?4:2;
    timing::Trial trial;
    const bool v=!std::strcmp(api,"vulkan"), d12=!std::strcmp(api,"d3d12");
    if (!v && !d12 && std::strcmp(api,"d3d11")) throw std::runtime_error("unknown backend");
    if (submittedFov && !integration)throw std::runtime_error("--submitted-fov requires quad integration");
    if (integration && (measuring || fullRect || (!v && !d12)))
        throw std::runtime_error("quad integration requires d3d12 or vulkan, no timing or --full-rect");
    if (float16 && !integration)
        throw std::runtime_error("--float16 requires quad integration");
    const auto server=std::strtoul(argv[2],nullptr,10);
    auto reader=integration?nullptr:std::make_unique<Reader>(server);
    std::printf("api=%s pid=%lu\n",api,GetCurrentProcessId());
    HMODULE module=LoadLibraryExA(argv[1],nullptr,LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR|LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    if (!module) throw std::runtime_error("OpenXR loader");
    auto get=std::bit_cast<PFN_xrGetInstanceProcAddr>(GetProcAddress(module,"xrGetInstanceProcAddr"));
    if (!get) throw std::runtime_error("xrGetInstanceProcAddr");
    XrInstance instance{};
    auto proc=[&](const char* name){
        PFN_xrVoidFunction fn{};
        check(get(instance,name,&fn),name);
        if (!fn) throw std::runtime_error(name);
        return fn;
    };
#define XR(name) auto name=std::bit_cast<PFN_##name>(proc(#name))
    XR(xrCreateInstance);
    XrInstanceCreateInfo create{XR_TYPE_INSTANCE_CREATE_INFO};
    strcpy_s(create.applicationInfo.applicationName,"PSVRP Texture Probe");
    create.applicationInfo.apiVersion=XR_MAKE_VERSION(1,0,0);
    const char* ext=v?"XR_KHR_vulkan_enable":d12?"XR_KHR_D3D12_enable":"XR_KHR_D3D11_enable";
    const char* extensions[]{ext,XR_VARJO_QUAD_VIEWS_EXTENSION_NAME};
    create.enabledExtensionCount=integration?2:1;
    create.enabledExtensionNames=extensions;
    check(xrCreateInstance(&create,&instance),"xrCreateInstance");
    XR(xrGetInstanceProperties); XR(xrGetSystem); XR(xrGetSystemProperties);
    XR(xrEnumerateViewConfigurationViews);
    XR(xrCreateSession); XR(xrCreateReferenceSpace); XR(xrEnumerateSwapchainFormats);
    XR(xrCreateSwapchain); XR(xrEnumerateSwapchainImages); XR(xrAcquireSwapchainImage);
    XR(xrWaitSwapchainImage); XR(xrReleaseSwapchainImage); XR(xrPollEvent); XR(xrBeginSession);
    XR(xrWaitFrame); XR(xrBeginFrame); XR(xrLocateViews); XR(xrEndFrame);
    XR(xrDestroySwapchain); XR(xrDestroySpace); XR(xrDestroySession); XR(xrDestroyInstance);
#undef XR
    XrInstanceProperties props{XR_TYPE_INSTANCE_PROPERTIES};
    check(xrGetInstanceProperties(instance,&props),"instance properties");
    XrSystemGetInfo info{XR_TYPE_SYSTEM_GET_INFO,nullptr,XR_FORM_FACTOR_HEAD_MOUNTED_DISPLAY};
    XrSystemId system{};
    check(xrGetSystem(instance,&info,&system),"xrGetSystem");
    XrSystemProperties hmd{XR_TYPE_SYSTEM_PROPERTIES};
    check(xrGetSystemProperties(instance,system,&hmd),"xrGetSystemProperties");
    auto version=props.runtimeVersion;
    std::printf("runtime=%s %u.%u.%u system=%s\n",props.runtimeName,unsigned(XR_VERSION_MAJOR(version)),
        unsigned(XR_VERSION_MINOR(version)),unsigned(XR_VERSION_PATCH(version)),hmd.systemName);
    if (!std::strstr(hmd.systemName,"psvrp_pro")) throw std::runtime_error("wrong HMD");
    uint32_t n{}, stripWidth=packedWidth, stripHeight=height[0];
    if (integration) {
        XrViewConfigurationView desc[4]{};
        for (auto& d:desc) d.type=XR_TYPE_VIEW_CONFIGURATION_VIEW;
        check(xrEnumerateViewConfigurationViews(instance,system,quad,4,&n,desc),"quad recommendations");
        if (n!=4) throw std::runtime_error("expected four recommendations");
        stripWidth=stripHeight=0;
        for (unsigned i=0;i<4;++i) {
            const auto w=desc[i].recommendedImageRectWidth, h=desc[i].recommendedImageRectHeight;
            std::printf("view=%u size=%ux%u offset=%u,0\n",i,w,h,packed?stripWidth:0);
            if (w<32 || h<32 || w>desc[i].maxImageRectWidth || h>desc[i].maxImageRectHeight ||
                w>16384-stripWidth || h>16384)
                throw std::runtime_error("invalid quad recommendations");
            quadPattern.views[i]={packed?stripWidth:0,w,h};
            if (packed) stripWidth+=w;
            stripHeight=std::max(stripHeight,h);
        }
    }
    auto gpu=(v?makeVulkan:d12?makeD3D12:makeD3D11)(instance,system,get);
    if(measuring)trial.init(server,*gpu);
    XrSessionCreateInfo ci{XR_TYPE_SESSION_CREATE_INFO,gpu->binding(),0,system};
    XrSession session{};
    check(xrCreateSession(instance,&ci,&session),"xrCreateSession");
    XrReferenceSpaceCreateInfo ref{XR_TYPE_REFERENCE_SPACE_CREATE_INFO};
    ref.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_LOCAL;
    ref.poseInReferenceSpace.orientation.w=1;
    XrSpace space{};
    check(xrCreateReferenceSpace(session,&ref,&space),"local space");
    check(xrEnumerateSwapchainFormats(session,0,&n,nullptr),"format count");
    std::vector<int64_t> formats(n);
    check(xrEnumerateSwapchainFormats(session,n,&n,formats.data()),"formats");
    int64_t format=gpu->format(formats,float16);
    XrSwapchain chains[4]{};
    const unsigned chainCount=packed?1:4;
    for (unsigned i=0;i<chainCount;++i) {
        XrSwapchainCreateInfo sc{XR_TYPE_SWAPCHAIN_CREATE_INFO};
        sc.usageFlags=XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT|XR_SWAPCHAIN_USAGE_SAMPLED_BIT;
        // In production mode the API layer must request transfer usage itself.
        if(measuring)sc.usageFlags|=XR_SWAPCHAIN_USAGE_TRANSFER_SRC_BIT;
        sc.format=format;
        sc.sampleCount=sc.faceCount=sc.arraySize=sc.mipCount=1;
        sc.width=packed?stripWidth:(integration?quadPattern.views[i].w:width[i]);
        sc.height=packed?stripHeight:(integration?quadPattern.views[i].h:height[i]);
        check(xrCreateSwapchain(session,&sc,&chains[i]),"xrCreateSwapchain");
        check(xrEnumerateSwapchainImages(chains[i],0,&n,nullptr),"image count");
        std::printf("chain=%u size=%ux%u format=%lld images=%u\n",i,sc.width,sc.height,format,n);
        gpu->enumerate(chains[i],xrEnumerateSwapchainImages,sc.width,sc.height,format);
    }

    Measurement result{packed,fullRect};
    unsigned submitted=0,changes=0;
    XrFovf lastInset{};
    bool running=false;
    const unsigned goal=integration?200:rounds;
    const auto deadline=GetTickCount64()+(measuring?22000:integration?15000:5500);
    while ((measuring?!trial.finished():submitted<goal) && GetTickCount64()<deadline) {
        XrEventDataBuffer event{XR_TYPE_EVENT_DATA_BUFFER};
        while (xrPollEvent(instance,&event)==XR_SUCCESS) {
            if (event.type==XR_TYPE_EVENT_DATA_SESSION_STATE_CHANGED) {
                auto s=reinterpret_cast<XrEventDataSessionStateChanged*>(&event)->state;
                if (s==XR_SESSION_STATE_READY) {
                    XrSessionBeginInfo begin{XR_TYPE_SESSION_BEGIN_INFO,nullptr,config};
                    check(xrBeginSession(session,&begin),"xrBeginSession");
                    running=true;
                } else if (s>=XR_SESSION_STATE_STOPPING) throw std::runtime_error("session interrupted");
            }
            event={XR_TYPE_EVENT_DATA_BUFFER};
        }
        if (!running) { Sleep(5); continue; }
        XrFrameState state{XR_TYPE_FRAME_STATE};
        check(xrWaitFrame(session,nullptr,&state),"xrWaitFrame");
        check(xrBeginFrame(session,nullptr),"xrBeginFrame");
        if(measuring && state.shouldRender)trial.enter(submitted+1,timing::now());
        XrFrameEndInfo end{XR_TYPE_FRAME_END_INFO,nullptr,state.predictedDisplayTime,XR_ENVIRONMENT_BLEND_MODE_OPAQUE};
        XrCompositionLayerProjectionView views[4]{};
        XrCompositionLayerProjection projection{XR_TYPE_COMPOSITION_LAYER_PROJECTION,nullptr,0,space,viewCount,views};
        const auto* header=reinterpret_cast<const XrCompositionLayerBaseHeader*>(&projection);
        if (state.shouldRender) {
            XrViewLocateInfo locate{XR_TYPE_VIEW_LOCATE_INFO,nullptr,config,state.predictedDisplayTime,space};
            XrView eyes[4]{{XR_TYPE_VIEW},{XR_TYPE_VIEW},{XR_TYPE_VIEW},{XR_TYPE_VIEW}};
            XrViewState flags{XR_TYPE_VIEW_STATE};
            check(xrLocateViews(session,&locate,&flags,viewCount,&n,eyes),"xrLocateViews");
            if (n!=viewCount) throw std::runtime_error("unexpected located view count");
            if (integration) {
                if (!(flags.viewStateFlags & XR_VIEW_STATE_ORIENTATION_VALID_BIT)) {
                    check(xrEndFrame(session,&end),"xrEndFrame without pose");
                    continue;
                }
                if(submittedFov)resizeProbeInsets(eyes);
                const auto& f=eyes[2].fov;
                if (submitted && (std::abs(f.angleLeft-lastInset.angleLeft)>1e-5f ||
                                  std::abs(f.angleUp-lastInset.angleUp)>1e-5f)) ++changes;
                lastInset=f;
                quadPattern.frame=submitted+1;
            }
            // Re-submit the last released images without acquiring or painting new ones.
            if (!measuring || trial.id==trial.content) {
                uint32_t indices[4]{},rgb[4]{};
                if (!integration) for (unsigned i=0;i<4;++i)
                    rgb[i]=measuring?((40+50*i)<<16)|trial.id:Measurement::marker(submitted,i);
                for (unsigned i=0;i<chainCount;++i) {
                    check(xrAcquireSwapchainImage(chains[i],nullptr,&indices[i]),"xrAcquireSwapchainImage");
                    XrSwapchainImageWaitInfo wait{XR_TYPE_SWAPCHAIN_IMAGE_WAIT_INFO,nullptr,1000000000};
                    check(xrWaitSwapchainImage(chains[i],&wait),"xrWaitSwapchainImage");
                    if (integration) quadPattern.firstView=i;
                    if (packed) gpu->paintPacked(chains[i],indices[i],rgb);
                    else gpu->paint(chains[i],indices[i],rgb[i]);
                }
                // The diagnostic modes inspect images before release, without the layer.
                if(measuring)trial.copy(*gpu,chains,indices,packed);
                else if(reader)result.inspect(submitted,indices,reader->sample());
                for (auto chain:chains) if (chain)
                    check(xrReleaseSwapchainImage(chain,nullptr),"xrReleaseSwapchainImage");
            }
            for (unsigned i=0;i<viewCount;++i) {
                views[i]={XR_TYPE_COMPOSITION_LAYER_PROJECTION_VIEW,nullptr,eyes[i].pose,eyes[i].fov,
                          {chains[packed?0:i],{{int32_t(packed?left[i]:0),0},{int32_t(width[i]),int32_t(height[i])}},0}};
                if (integration) {
                    const auto [x,w,h]=quadPattern.views[i];
                    views[i].subImage.imageRect={{int32_t(x),0},{int32_t(w),int32_t(h)}};
                }
                // Diagnostic only. Present the entire strip to both eyes to
                // see whether SteamVR copies exactly the requested rectangle.
                if (fullRect) views[i].subImage.imageRect={{0,0},{int32_t(packedWidth),int32_t(height[0])}};
            }
            end.layerCount=1;
            end.layers=&header;
        }
        if(measuring && end.layerCount)trial.submit();
        check(xrEndFrame(session,&end),"xrEndFrame");
        if(measuring && end.layerCount)trial.returned(state.predictedDisplayTime);
        submitted+=end.layerCount;
    }
    if(measuring)trial.report();
    for (auto chain:chains) if (chain) check(xrDestroySwapchain(chain),"destroy chain");
    check(xrDestroySpace(space),"destroy space");
    check(xrDestroySession(session),"destroy session");
    check(xrDestroyInstance(instance),"destroy instance");
    if (integration) {
        std::printf("api=%s packed=%d quad_submitted=%u inset_changes=%u\n",api,int(packed),submitted,changes);
        return submitted==goal?0:2;
    }
    return measuring || result.report(api,submitted)?0:2;
} catch (const std::exception& e) {
    std::fprintf(stderr,"Texture probe failed: %s\n",e.what());
    return 1;
}
