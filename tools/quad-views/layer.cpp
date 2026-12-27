// x64 OpenXR layer for PSVRP Direct Mode. SteamVR
// owns the session and all swapchains. No hooks, global registration or
// private D3D resources are needed here.
#define XR_USE_GRAPHICS_API_D3D11
#define XR_NO_PROTOTYPES
#include <windows.h>
#include <d3d11.h>
#include <openxr/openxr.h>
#include <openxr/openxr_platform.h>
#include <openxr/openxr_loader_negotiation.h>
#include <algorithm>
#include <atomic>
#include <cstdio>
#include <cstring>
#include <deque>
#include <memory>
#include <mutex>
#include <unordered_map>
#include <vector>
#include "bridge.h"

namespace {
#ifdef PSVRP_AUTOMATIC_LAYER
constexpr char layerName[]="XR_APILAYER_PSVRP_auto_quad_views";
#else
constexpr char layerName[]="XR_APILAYER_PSVRP_quad_views";
#endif
constexpr auto quad=XR_VIEW_CONFIGURATION_TYPE_PRIMARY_QUAD_VARJO;
constexpr auto stereo=XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO;

// Opt-in trace of the application's side of the layer. Count projection
// views, not layers or swapchains. No eye data, images or app arguments.
struct ViewTrace {
    wchar_t path[MAX_PATH]{};
    std::atomic_uint frames{},lastViews{};
    void init() {
        DWORD n=GetEnvironmentVariableW(L"PSVRP_QUAD_TRACE",path,MAX_PATH);
        if (!n || n>=MAX_PATH) path[0]=0;
    }
    explicit operator bool() const {return path[0]!=0;}
    template<typename... T> void log(const char* fmt,T... args) const {
        FILE* file=nullptr;
        if (!*this || _wfopen_s(&file,path,L"a")!=0) return;
        std::fprintf(file,"pid=%lu ",GetCurrentProcessId());
        std::fprintf(file,fmt,args...);
        std::fputc('\n',file);
        std::fclose(file);
    }
    void projection(const XrFrameEndInfo* info,XrResult result) {
        if(!*this || XR_FAILED(result) || !info || !info->layers)return;
        for(uint32_t i=0;i<info->layerCount;i++){
            auto* base=info->layers[i];
            if(!base || base->type!=XR_TYPE_COMPOSITION_LAYER_PROJECTION)continue;
            auto* p=reinterpret_cast<const XrCompositionLayerProjection*>(base);
            unsigned current=++frames;
            if(lastViews.exchange(p->viewCount)!=p->viewCount || current%120==0)
                log("xrEndFrame projections=%u views=%u layers=%u",current,p->viewCount,info->layerCount);
            if((current==1 || current==120) && p->views)
                for(unsigned j=0;j<p->viewCount;j++) {
                    const auto& image=p->views[j].subImage;
                    auto& r=image.imageRect;
                    log("view=%u same_chain_as_left=%d array=%u x=%d y=%d width=%d height=%d",j,
                        int(image.swapchain==p->views[0].subImage.swapchain),image.imageArrayIndex,
                        r.offset.x,r.offset.y,r.extent.width,r.extent.height);
                }
        }
    }
};

#define QUAD_COMMANDS(X) \
    X(xrGetSystemProperties) X(xrEnumerateViewConfigurations) \
    X(xrGetViewConfigurationProperties) X(xrEnumerateViewConfigurationViews) \
    X(xrEnumerateEnvironmentBlendModes) X(xrCreateSession) X(xrDestroySession) \
    X(xrBeginSession) X(xrEndSession) X(xrLocateViews) X(xrEndFrame) \
    X(xrCreateSwapchain) X(xrDestroySwapchain) X(xrEnumerateSwapchainImages) \
    X(xrAcquireSwapchainImage) X(xrWaitSwapchainImage) X(xrReleaseSwapchainImage)

struct Next {
    PFN_xrGetInstanceProcAddr get{};
    PFN_xrDestroyInstance xrDestroyInstance{};
#define FIELD(name) PFN_##name name{};
    QUAD_COMMANDS(FIELD)
#undef FIELD
};

struct Session {
    bool active{};
    uint64_t published{},fallback{};
    uint64_t changes[2]{};
    XrFovf last[2]{};
};

struct Chain {
    XrSession session;
    uint32_t width,height;
    // Images are borrowed until xrDestroySwapchain. Successful waits and
    // releases advance in acquire order, not in swapchain index order.
    std::vector<ID3D11Texture2D*> images;
    std::deque<uint32_t> acquired;
    size_t waited{};
    uint32_t released=UINT32_MAX;

    ID3D11Texture2D* image(uint32_t index) const {
        return index<images.size()?images[index]:nullptr;
    }
};

struct Layer {
    Next next;
    ViewTrace trace;
    bool enabled{},foveated{},followGaze{};
    std::mutex mutex;
    psvrp_quad::Bridge bridge;
    std::unordered_map<XrSession,Session> sessions;
    std::unordered_map<XrSwapchain,Chain> chains;

    bool active(XrSession session) const {
        auto it=sessions.find(session);
        return it!=sessions.end() && it->second.active;
    }
    bool submit(XrSession session,XrTime time,const XrCompositionLayerProjectionView* views) {
        ID3D11Texture2D* images[4]{};
        for (unsigned i=0;i<4;++i) {
            const auto& sub=views[i].subImage;
            auto it=chains.find(sub.swapchain);
            if (it==chains.end() || it->second.session!=session) return false;
            auto& chain=it->second;
            if (sub.imageArrayIndex) return false;
            images[i]=chain.image(chain.released);
            if (!images[i]) return false;
        }
        return bridge.publish(time,views,images);
    }
};

// The desktop OpenXR loader has one active instance. xrDestroyInstance is
// externally synchronized over all children. Do not hold the state lock
// across downstream calls, especially waits on another application thread.
std::unique_ptr<Layer> state;

template<class T>
const T* findIn(const void* next,XrStructureType type) {
    for (auto p=static_cast<const XrBaseInStructure*>(next);p;p=p->next)
        if (p->type==type) return reinterpret_cast<const T*>(p);
    return nullptr;
}

XrResult XRAPI_CALL xrDestroyInstance(XrInstance instance) {
    state->trace.log("xrDestroyInstance projections=%u last_views=%u",
                     state->trace.frames.load(),state->trace.lastViews.load());
    auto result=state->next.xrDestroyInstance(instance);
    if (XR_SUCCEEDED(result)) state.reset();
    return result;
}

XrResult XRAPI_CALL xrGetSystemProperties(XrInstance instance,XrSystemId id,XrSystemProperties* props) {
    auto result=state->next.xrGetSystemProperties(instance,id,props);
    if (XR_SUCCEEDED(result) && state->foveated) {
        for (auto p=static_cast<XrBaseOutStructure*>(props->next);p;p=p->next)
            if (p->type==XR_TYPE_SYSTEM_FOVEATED_RENDERING_PROPERTIES_VARJO)
                reinterpret_cast<XrSystemFoveatedRenderingPropertiesVARJO*>(p)->supportsFoveatedRendering=XR_TRUE;
    }
    return result;
}

XrResult XRAPI_CALL xrEnumerateViewConfigurations(XrInstance instance,XrSystemId id,uint32_t cap,
                                                  uint32_t* count,XrViewConfigurationType* types) {
    if (!count || (cap && !types)) return XR_ERROR_VALIDATION_FAILURE;
    auto& enumerate=state->next.xrEnumerateViewConfigurations;
    uint32_t base=0;
    auto result=enumerate(instance,id,0,&base,nullptr);
    if (XR_FAILED(result)) return result;
    *count=base+1;
    if (!cap) return XR_SUCCESS;
    if (cap<=base) return XR_ERROR_SIZE_INSUFFICIENT;
    // Some engines select the first supported configuration. Keep the
    // original stereo option available and let the app decide at begin.
    result=enumerate(instance,id,base,&base,types+1);
    if (XR_SUCCEEDED(result)) {
        types[0]=quad;
        state->trace.log("xrEnumerateViewConfigurations count=%u preferred=%d",base+1,int(quad));
    }
    return result;
}

XrResult XRAPI_CALL xrGetViewConfigurationProperties(XrInstance instance,XrSystemId id,
        XrViewConfigurationType type,XrViewConfigurationProperties* props) {
    auto result=state->next.xrGetViewConfigurationProperties(instance,id,type==quad?stereo:type,props);
    if (type==quad && XR_SUCCEEDED(result)) {
        props->viewConfigurationType=quad;
        props->fovMutable=XR_FALSE;
    }
    return result;
}

XrResult XRAPI_CALL xrEnumerateEnvironmentBlendModes(XrInstance instance,XrSystemId id,
        XrViewConfigurationType type,uint32_t cap,uint32_t* count,XrEnvironmentBlendMode* modes) {
    return state->next.xrEnumerateEnvironmentBlendModes(instance,id,type==quad?stereo:type,cap,count,modes);
}

XrResult XRAPI_CALL xrEnumerateViewConfigurationViews(XrInstance instance,XrSystemId id,
        XrViewConfigurationType type,uint32_t cap,uint32_t* count,XrViewConfigurationView* views) {
    auto& enumerate=state->next.xrEnumerateViewConfigurationViews;
    if (type!=quad) return enumerate(instance,id,type,cap,count,views);
    if (!count || (cap && !views)) return XR_ERROR_VALIDATION_FAILURE;
    XrViewConfigurationView original[2]={{XR_TYPE_VIEW_CONFIGURATION_VIEW},{XR_TYPE_VIEW_CONFIGURATION_VIEW}};
    uint32_t n=0;
    auto result=enumerate(instance,id,stereo,2,&n,original);
    if (XR_FAILED(result)) return result;
    if (n!=2) return XR_ERROR_VIEW_CONFIGURATION_TYPE_UNSUPPORTED;
    *count=4;
    if (!cap) return XR_SUCCESS;
    if (cap<4) return XR_ERROR_SIZE_INSUFFICIENT;
    std::lock_guard guard(state->mutex);
    const auto geometry=state->bridge.dimensions();
    for (unsigned i=0;i<4;++i) {
        if (views[i].type!=XR_TYPE_VIEW_CONFIGURATION_VIEW) return XR_ERROR_VALIDATION_FAILURE;
        const auto size=i<2?geometry.wide:geometry.detail;
        auto next=views[i].next;
        views[i]=original[i%2];
        views[i].next=next;
        views[i].recommendedImageRectWidth=std::min(size.width,views[i].maxImageRectWidth);
        views[i].recommendedImageRectHeight=std::min(size.height,views[i].maxImageRectHeight);
        views[i].recommendedSwapchainSampleCount=views[i].maxSwapchainSampleCount=1;
    }
    return XR_SUCCESS;
}

XrResult XRAPI_CALL xrCreateSession(XrInstance instance,const XrSessionCreateInfo* info,XrSession* session) {
    auto result=state->next.xrCreateSession(instance,info,session);
    if (XR_SUCCEEDED(result) && findIn<XrGraphicsBindingD3D11KHR>(info->next,XR_TYPE_GRAPHICS_BINDING_D3D11_KHR)) {
        std::lock_guard guard(state->mutex);
        state->sessions.try_emplace(*session);
    }
    return result;
}

XrResult XRAPI_CALL xrDestroySession(XrSession session) {
    auto result=state->next.xrDestroySession(session);
    if (XR_SUCCEEDED(result)) {
        std::lock_guard guard(state->mutex);
        state->sessions.erase(session);
        std::erase_if(state->chains,[session](const auto& it){return it.second.session==session;});
    }
    return result;
}

XrResult XRAPI_CALL xrBeginSession(XrSession session,const XrSessionBeginInfo* info) {
    if (!state->enabled || !info || info->primaryViewConfigurationType!=quad) {
        auto result=state->next.xrBeginSession(session,info);
        if(info)state->trace.log("xrBeginSession config=%d result=%d",int(info->primaryViewConfigurationType),int(result));
        return result;
    }
    {
        std::lock_guard guard(state->mutex);
        if (!state->sessions.contains(session)) return XR_ERROR_VIEW_CONFIGURATION_TYPE_UNSUPPORTED;
    }
    XrSessionBeginInfo begin=*info;
    begin.primaryViewConfigurationType=stereo;
    auto result=state->next.xrBeginSession(session,&begin);
    state->trace.log("xrBeginSession config=%d result=%d",int(quad),int(result));
    if (XR_SUCCEEDED(result)) {
        std::lock_guard guard(state->mutex);
        state->sessions.at(session)=Session{true};
#ifndef PSVRP_AUTOMATIC_LAYER
        const auto size=state->bridge.dimensions();
        std::fprintf(stderr,"PSVRP quad session wide=%ux%u detail=%ux%u\n",
                     size.wide.width,size.wide.height,size.detail.width,size.detail.height);
#endif
    }
    return result;
}

XrResult XRAPI_CALL xrEndSession(XrSession session) {
    auto result=state->next.xrEndSession(session);
    if (XR_SUCCEEDED(result)) {
        std::lock_guard guard(state->mutex);
        if (state->active(session)) state->sessions.at(session).active=false;
    }
    return result;
}

XrResult XRAPI_CALL xrLocateViews(XrSession session,const XrViewLocateInfo* info,XrViewState* flags,
                                   uint32_t cap,uint32_t* count,XrView* views) {
    auto& locate=state->next.xrLocateViews;
    if (!info || info->viewConfigurationType!=quad) return locate(session,info,flags,cap,count,views);
    if (!flags || !count || (cap && !views)) return XR_ERROR_VALIDATION_FAILURE;
    if (cap && cap<4) { *count=4; return XR_ERROR_SIZE_INSUFFICIENT; }
    if (cap && (views[2].type!=XR_TYPE_VIEW || views[3].type!=XR_TYPE_VIEW)) return XR_ERROR_VALIDATION_FAILURE;
    auto input=*info;
    input.viewConfigurationType=stereo;
    const auto* foveation=findIn<XrViewLocateFoveatedRenderingVARJO>(info->next,XR_TYPE_VIEW_LOCATE_FOVEATED_RENDERING_VARJO);
    if (foveation && input.next==foveation) input.next=foveation->next;
    auto result=locate(session,&input,flags,cap?2:0,count,views);
    if (XR_FAILED(result)) return result;
    if (*count!=2) return XR_ERROR_VIEW_CONFIGURATION_TYPE_UNSUPPORTED;
    *count=4;
    if (cap) {
        std::lock_guard guard(state->mutex);
        // Respect the app's per-locate switch when it uses the VARJO
        // extension. The compatibility mode only applies to quad-only apps.
        const bool follow=state->foveated ? foveation && foveation->foveatedRenderingActive : state->followGaze;
        state->bridge.locate(info->displayTime,follow,views);
    }
    return result;
}

XrResult XRAPI_CALL xrCreateSwapchain(XrSession session,const XrSwapchainCreateInfo* info,XrSwapchain* chain) {
    auto result=state->next.xrCreateSwapchain(session,info,chain);
    if(info && state->trace)state->trace.log("xrCreateSwapchain size=%ux%u samples=%u array=%u format=%lld result=%d",
        info->width,info->height,info->sampleCount,info->arraySize,static_cast<long long>(info->format),int(result));
    if (XR_SUCCEEDED(result) && (info->usageFlags&XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT) &&
        info->sampleCount==1 && info->arraySize==1 && info->faceCount==1 && info->mipCount==1) {
        std::lock_guard guard(state->mutex);
        if (state->sessions.contains(session)) state->chains.emplace(*chain,Chain{session,info->width,info->height});
    }
    return result;
}

XrResult XRAPI_CALL xrDestroySwapchain(XrSwapchain chain) {
    auto result=state->next.xrDestroySwapchain(chain);
    if (XR_SUCCEEDED(result)) {
        std::lock_guard guard(state->mutex);
        state->chains.erase(chain);
    }
    return result;
}

XrResult XRAPI_CALL xrEnumerateSwapchainImages(XrSwapchain chain,uint32_t cap,uint32_t* count,
                                              XrSwapchainImageBaseHeader* images) {
    auto result=state->next.xrEnumerateSwapchainImages(chain,cap,count,images);
    if (XR_SUCCEEDED(result) && cap && *count && images[0].type==XR_TYPE_SWAPCHAIN_IMAGE_D3D11_KHR) {
        std::lock_guard guard(state->mutex);
        if (auto it=state->chains.find(chain);it!=state->chains.end()) {
            const auto* typed=reinterpret_cast<const XrSwapchainImageD3D11KHR*>(images);
            auto& list=it->second.images;
            list.resize(*count);
            for (uint32_t i=0;i<*count;++i) list[i]=typed[i].texture;
        }
    }
    return result;
}

XrResult XRAPI_CALL xrAcquireSwapchainImage(XrSwapchain chain,const XrSwapchainImageAcquireInfo* info,uint32_t* index) {
    auto result=state->next.xrAcquireSwapchainImage(chain,info,index);
    if (XR_SUCCEEDED(result)) {
        std::lock_guard guard(state->mutex);
        if (auto it=state->chains.find(chain);it!=state->chains.end()) it->second.acquired.push_back(*index);
    }
    return result;
}

XrResult XRAPI_CALL xrWaitSwapchainImage(XrSwapchain chain,const XrSwapchainImageWaitInfo* info) {
    auto result=state->next.xrWaitSwapchainImage(chain,info);
    if (XR_SUCCEEDED(result) && result!=XR_TIMEOUT_EXPIRED) {
        std::lock_guard guard(state->mutex);
        if (auto it=state->chains.find(chain);it!=state->chains.end()) {
            auto& sc=it->second;
            if (sc.waited<sc.acquired.size()) {
                auto index=sc.acquired[sc.waited++];
                if (sc.released==index) sc.released=UINT32_MAX;
                if (auto* image=sc.image(index);image && state->active(sc.session)) state->bridge.reclaim(image);
            }
        }
    }
    return result;
}

XrResult XRAPI_CALL xrReleaseSwapchainImage(XrSwapchain chain,const XrSwapchainImageReleaseInfo* info) {
    auto result=state->next.xrReleaseSwapchainImage(chain,info);
    if (XR_SUCCEEDED(result)) {
        std::lock_guard guard(state->mutex);
        if (auto it=state->chains.find(chain);it!=state->chains.end()) {
            auto& sc=it->second;
            if (sc.waited) {
                sc.released=sc.acquired.front();
                sc.acquired.pop_front();
                --sc.waited;
            }
        }
    }
    return result;
}

XrResult XRAPI_CALL xrEndFrame(XrSession session,const XrFrameEndInfo* info) {
    bool active;
    {
        std::lock_guard guard(state->mutex);
        active=state->active(session);
    }
    if (!active || !info || !info->layerCount) {
        auto result=state->next.xrEndFrame(session,info);
        state->trace.projection(info,result);
        return result;
    }
    if (!info->layers) return XR_ERROR_VALIDATION_FAILURE;
    const XrCompositionLayerProjection* projection=nullptr;
    uint32_t index=0;
    for (uint32_t i=0;i<info->layerCount;++i) {
        if (!info->layers[i]) return XR_ERROR_LAYER_INVALID;
        if (info->layers[i]->type!=XR_TYPE_COMPOSITION_LAYER_PROJECTION) continue;
        if (projection) return XR_ERROR_LAYER_INVALID; // One four-view scene per frame.
        index=i;
        projection=reinterpret_cast<const XrCompositionLayerProjection*>(info->layers[i]);
    }
    if (!projection) return state->next.xrEndFrame(session,info);
    if (projection->viewCount!=4 || !projection->views) return XR_ERROR_LAYER_INVALID;
    XrCompositionLayerProjection wide=*projection;
    wide.viewCount=2;
    XrFrameEndInfo end=*info;
    auto* base=reinterpret_cast<const XrCompositionLayerBaseHeader*>(&wide);
    std::vector<const XrCompositionLayerBaseHeader*> list;
    if (end.layerCount==1) end.layers=&base;
    else {
        list.assign(info->layers,info->layers+info->layerCount);
        list[index]=base;
        end.layers=list.data();
    }
    {
        std::lock_guard guard(state->mutex);
        bool ok=state->submit(session,info->displayTime,projection->views);
        auto& stats=state->sessions.at(session);
        if (++(ok?stats.published:stats.fallback)==1) {
            state->trace.log("atlas metadata=%s",ok?"published":"wide-only");
#ifndef PSVRP_AUTOMATIC_LAYER
            std::fprintf(stderr,"PSVRP quad frame %s\n",ok?"published":"wide-only fallback");
#endif
        }
        if (state->trace && ok) {
            // Count the two inset frusta returned by the application, not
            // gaze samples or locate calls (several may target one frame).
            for (int eye=0;eye<2;++eye) {
                const auto& fov=projection->views[eye+2].fov;
                if (stats.published>1 && std::memcmp(&stats.last[eye],&fov,sizeof(fov))) ++stats.changes[eye];
                stats.last[eye]=fov;
            }
            if (stats.published%120==0)
                state->trace.log("insets published=%llu changes_left=%llu changes_right=%llu fallback=%llu",
                    stats.published,stats.changes[0],stats.changes[1],stats.fallback);
        }
    }
    // Pass the original wide swapchains through, even when metadata could
    // not be published. SteamVR must never see the extra two views.
    auto result=state->next.xrEndFrame(session,&end);
    state->trace.projection(info,result);
    return result;
}

// Keep allocation and helper exceptions from crossing the OpenXR C ABI.
template<auto Fn> struct Boundary;
template<class... Args,XrResult (XRAPI_PTR *Fn)(Args...)>
struct Boundary<Fn> {
    static XrResult XRAPI_CALL invoke(Args... args) try { return Fn(args...); }
    catch (const std::bad_alloc&) { return XR_ERROR_OUT_OF_MEMORY; }
    catch (...) { return XR_ERROR_RUNTIME_FAILURE; }
};

XrResult XRAPI_CALL xrGetInstanceProcAddr(XrInstance instance,const char* name,PFN_xrVoidFunction* fn) {
    if (!fn || !name) return XR_ERROR_VALIDATION_FAILURE;
    *fn=nullptr;
    if (!state) return XR_ERROR_HANDLE_INVALID;
#define INTERCEPT(cmd) if (!std::strcmp(name,#cmd)) { \
    *fn=reinterpret_cast<PFN_xrVoidFunction>(&Boundary<&cmd>::invoke); return XR_SUCCESS; }
    INTERCEPT(xrGetInstanceProcAddr)
    INTERCEPT(xrDestroyInstance)
    if (state->enabled) { QUAD_COMMANDS(INTERCEPT) }
    else if(state->trace){
        if(state->next.xrBeginSession){INTERCEPT(xrBeginSession)}
        if(state->next.xrEndFrame){INTERCEPT(xrEndFrame)}
    }
#undef INTERCEPT
    return state->next.get(instance,name,fn);
}

XrResult XRAPI_CALL createInstance(const XrInstanceCreateInfo* info,const XrApiLayerCreateInfo* chain,
                                   XrInstance* instance) {
    if (!info || !instance || !chain || !chain->nextInfo || !chain->nextInfo->nextCreateApiLayerInstance ||
        !chain->nextInfo->nextGetInstanceProcAddr) return XR_ERROR_INITIALIZATION_FAILED;
    if (state) return XR_ERROR_LIMIT_REACHED;
    bool wantsQuad=false,wantsFoveation=false,d3d11=false;
    std::vector<const char*> pass;
    for (uint32_t i=0;i<info->enabledExtensionCount;++i) {
        auto name=info->enabledExtensionNames[i];
        if (!std::strcmp(name,XR_VARJO_QUAD_VIEWS_EXTENSION_NAME)) wantsQuad=true;
        else if (!std::strcmp(name,XR_VARJO_FOVEATED_RENDERING_EXTENSION_NAME)) wantsFoveation=true;
        else {
            if (!std::strcmp(name,XR_KHR_D3D11_ENABLE_EXTENSION_NAME)) d3d11=true;
            pass.push_back(name);
        }
    }
    auto context=std::make_unique<Layer>();
#ifndef PSVRP_AUTOMATIC_LAYER
    context->trace.init();
#endif
    context->trace.log("xrCreateInstance api=%u.%u quad_requested=%d foveation_requested=%d d3d11=%d",
        unsigned(XR_VERSION_MAJOR(info->applicationInfo.apiVersion)),unsigned(XR_VERSION_MINOR(info->applicationInfo.apiVersion)),
        int(wantsQuad),int(wantsFoveation),int(d3d11));
    auto& next=context->next;
    next.get=chain->nextInfo->nextGetInstanceProcAddr;
    auto forwarded=*info;
    forwarded.enabledExtensionCount=uint32_t(pass.size());
    forwarded.enabledExtensionNames=pass.empty()?nullptr:pass.data();
    XrApiLayerCreateInfo lower=*chain;
    lower.nextInfo=chain->nextInfo->next;
    auto result=chain->nextInfo->nextCreateApiLayerInstance(&forwarded,&lower,instance);
    if (XR_FAILED(result)) return result;
    if (XR_FAILED(next.get(*instance,"xrDestroyInstance",reinterpret_cast<PFN_xrVoidFunction*>(&next.xrDestroyInstance))))
        return XR_ERROR_INITIALIZATION_FAILED;
    context->foveated=wantsFoveation;
    if (wantsQuad && d3d11) {
#ifdef PSVRP_AUTOMATIC_LAYER
        DWORD server=0;
        PFN_xrGetInstanceProperties properties{};
        XrInstanceProperties runtime{XR_TYPE_INSTANCE_PROPERTIES};
        if(XR_SUCCEEDED(next.get(*instance,"xrGetInstanceProperties",reinterpret_cast<PFN_xrVoidFunction*>(&properties))) &&
           properties && XR_SUCCEEDED(properties(*instance,&runtime)) &&
           std::strncmp(runtime.runtimeName,"SteamVR",7)==0) {
            // The desktop core publishes one vrserver PID for the session.
            HANDLE file=OpenFileMappingW(FILE_MAP_READ,FALSE,L"Local\\PSVRP_Pro_QuadSession_1");
            if(file){
                auto* pid=static_cast<const DWORD*>(MapViewOfFile(file,FILE_MAP_READ,0,0,sizeof(DWORD)));
                if(pid){server=*pid;UnmapViewOfFile(pid);}
                CloseHandle(file);
            }
        }
#else
        wchar_t pid[20]{},value[2]{};
        DWORD len=GetEnvironmentVariableW(L"PSVRP_QUAD_SERVER",pid,20);
        const DWORD server=len && len<20 ? wcstoul(pid,nullptr,10) : 0;
#endif
        bool complete=true;
#define RESOLVE(name) if (XR_FAILED(next.get(*instance,#name,reinterpret_cast<PFN_xrVoidFunction*>(&next.name))) \
        || !next.name) complete=false;
        QUAD_COMMANDS(RESOLVE)
#undef RESOLVE
        context->enabled=complete && context->bridge.open(server);
        context->followGaze=context->enabled && !wantsFoveation;
#ifndef PSVRP_AUTOMATIC_LAYER
        context->followGaze=context->followGaze &&
            GetEnvironmentVariableW(L"PSVRP_QUAD_FOLLOW_GAZE",value,2)==1 && value[0]==L'1';
        context->trace.log("quad_gaze_override=%d",int(context->followGaze));
        if (!context->enabled) std::fprintf(stderr,"PSVRP quad unavailable, retaining stereo\n");
#endif
    }
    if(context->trace && !context->enabled){
        next.get(*instance,"xrBeginSession",reinterpret_cast<PFN_xrVoidFunction*>(&next.xrBeginSession));
        next.get(*instance,"xrEndFrame",reinterpret_cast<PFN_xrVoidFunction*>(&next.xrEndFrame));
    }
    context->trace.log("quad_bridge=%d",int(context->enabled));
    state=std::move(context);
    return result;
}
} // namespace

extern "C" __declspec(dllexport) XRAPI_ATTR XrResult XRAPI_CALL xrNegotiateLoaderApiLayerInterface(
        const XrNegotiateLoaderInfo* loader,const char* name,XrNegotiateApiLayerRequest* request) {
    if (!loader || !name || std::strcmp(name,layerName) || !request ||
        loader->structType!=XR_LOADER_INTERFACE_STRUCT_LOADER_INFO ||
        loader->structSize!=sizeof(*loader) || loader->structVersion!=XR_LOADER_INFO_STRUCT_VERSION ||
        request->structType!=XR_LOADER_INTERFACE_STRUCT_API_LAYER_REQUEST ||
        request->structSize!=sizeof(*request) || request->structVersion!=XR_API_LAYER_INFO_STRUCT_VERSION ||
        loader->minInterfaceVersion>XR_CURRENT_LOADER_API_LAYER_VERSION ||
        loader->maxInterfaceVersion<XR_CURRENT_LOADER_API_LAYER_VERSION ||
        loader->maxApiVersion<XR_MAKE_VERSION(1,0,0) || loader->minApiVersion>XR_CURRENT_API_VERSION)
        return XR_ERROR_INITIALIZATION_FAILED;
    request->layerInterfaceVersion=XR_CURRENT_LOADER_API_LAYER_VERSION;
    request->layerApiVersion=std::min<XrVersion>(loader->maxApiVersion,XR_CURRENT_API_VERSION);
    request->getInstanceProcAddr=xrGetInstanceProcAddr;
    request->createApiLayerInstance=Boundary<&createInstance>::invoke;
    return XR_SUCCESS;
}
