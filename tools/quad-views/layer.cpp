// SteamVR owns all swapchains. Only the D3D12 and Vulkan paths copy insets.
#define XR_USE_GRAPHICS_API_D3D11
#define XR_USE_GRAPHICS_API_D3D12
#define XR_USE_GRAPHICS_API_VULKAN
#define VK_USE_PLATFORM_WIN32_KHR
#define VK_NO_PROTOTYPES
#define XR_NO_PROTOTYPES
#include <windows.h>
#include <d3d11.h>
#include <d3d12.h>
#include <vulkan/vulkan.h>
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
#include "eye_space.h"
#include "copy_source.h"
#include "vk_extensions.h"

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

#define EYE_COMMANDS(X) \
    X(xrEnumerateReferenceSpaces) X(xrGetReferenceSpaceBoundsRect) \
    X(xrCreateReferenceSpace) X(xrDestroySpace) X(xrLocateSpace)

using psvrp_quad::Api;
struct Next {
    PFN_xrLocateSpaces xrLocateSpaces{};
    PFN_xrLocateSpacesKHR xrLocateSpacesKHR{};
    PFN_xrGetVulkanDeviceExtensionsKHR extensions{};
    PFN_xrCreateVulkanDeviceKHR createDevice{};
    PFN_xrGetInstanceProcAddr get{};
    PFN_xrDestroyInstance xrDestroyInstance{};
#define FIELD(name) PFN_##name name{};
    QUAD_COMMANDS(FIELD)
    EYE_COMMANDS(FIELD)
#undef FIELD
};

struct Session {
    Api api{};
    ID3D11Device* dx11{};
    XrGraphicsBindingD3D12KHR dx{};
    XrGraphicsBindingVulkanKHR vk{};
    bool timeline{},attempted{};
    std::shared_ptr<psvrp_quad::Source> source;
    void prepare(DWORD owner) noexcept {
        if(api==Api::dx11 || attempted)return;
        attempted=true;
        try {
            auto gpu=api==Api::dx12?
                psvrp_quad::makeDx(reinterpret_cast<const XrBaseInStructure*>(&dx)):
                psvrp_quad::makeVk(reinterpret_cast<const XrBaseInStructure*>(&vk),timeline);
            auto copy=std::make_shared<psvrp_quad::Source>();
            if(copy->start(owner,std::move(gpu)))source=std::move(copy);
        } catch(...) { /* Keep the real session and its wide views. */ }
    }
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
    DXGI_FORMAT format{};
    Api api{};
    bool candidate{},publishedDirect{};
    psvrp_quad::Picture picture;
    std::vector<uint64_t> images;
    std::deque<uint32_t> acquired;
    size_t waited{};
    uint32_t released=UINT32_MAX;

    uint64_t image(uint32_t index) const {
        return index<images.size()?images[index]:0;
    }
};

struct Layer {
    Next next;
    ViewTrace trace;
    bool enabled{},foveated{},followGaze{};
    std::mutex mutex;
    psvrp_quad::Bridge bridge;
    std::mutex eyeMutex;
    psvrp_quad::EyeSpaces eyes;
    std::unordered_map<XrSession,Session> sessions;
    std::unordered_map<XrSwapchain,Chain> chains;

    VkDevice timelineDevice{};
    bool active(XrSession session) const {
        auto it=sessions.find(session);
        return it!=sessions.end() && it->second.active;
    }
    // A session may end without acquiring its last images again, or the
    // game may rebuild a swapchain and receive the same DXGI handles.
    void retire(Chain& c) {
        if(!c.publishedDirect)return;
        for(auto src:c.images)if(src)bridge.reclaim(reinterpret_cast<ID3D11Texture2D*>(src));
        c.publishedDirect=false;
    }
    void retire(XrSession session) {
        for(auto& [_,c]:chains)if(c.session==session)retire(c);
    }
    bool submit(XrSession session,XrTime time,const XrCompositionLayerProjectionView* views,
                psvrp_quad::CopyFrame& f,psvrp_quad::Picture (&pins)[2]) {
        auto& app=sessions.at(session);
        const auto g=bridge.dimensions();
        const bool packed=views[0].subImage.swapchain==views[1].subImage.swapchain;
        ID3D11Texture2D* images[4]{};
        for(unsigned i=0;i<4;++i) {
            const auto& sub=views[i].subImage;
            auto it=chains.find(sub.swapchain);
            if(it==chains.end() || it->second.session!=session || sub.imageArrayIndex)return false;
            auto& c=it->second;
            auto src=c.image(c.released);
            if(!src)return false;
            if(app.api==Api::dx11) {
                images[i]=reinterpret_cast<ID3D11Texture2D*>(src);
                continue;
            }
            auto view=i<2?g.wide:g.detail, actual=packed?g.strip():view;
            auto r=sub.imageRect;
            if(c.width!=actual.width || c.height!=actual.height || r.offset.y ||
               r.offset.x!=int(packed?g.left(i):0) || r.extent.width!=int(view.width) ||
               r.extent.height!=int(view.height))return false;
            if(packed && sub.swapchain!=views[0].subImage.swapchain)return false;
            if(!packed)for(unsigned j=0;j<i;j++)if(sub.swapchain==views[j].subImage.swapchain)return false;
            if(i>=2){
                if(!c.picture)return false;
                pins[i-2]=c.picture;
                f.image[i-2]=*pins[i-2];
            }
        }
        if(app.api==Api::dx11) {
            if(!bridge.publish(time,views,images,session))return false;
            for(unsigned i=0;i<4;++i)chains.at(views[i].subImage.swapchain).publishedDirect=true;
            return true;
        }
        if(!app.source)return false;
        f.api=app.api;
        f.packed=packed;
        f.session=app.source->key();
        return bridge.beginCopy(time,views,f,session);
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
    for(auto& [_,c]:state->chains)state->retire(c);
    for(auto& [_,s]:state->sessions)if(s.source)s.source->drain();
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
        // Insets are mutable. The outer pair is forwarded to the stereo
        // runtime, so its capability limits what the whole configuration offers.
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

XrResult XRAPI_CALL xrGetVulkanDeviceExtensionsKHR(XrInstance instance,XrSystemId system,uint32_t cap,
                                                  uint32_t* count,char* names){
    return psvrp_quad::deviceExtensions(state->next.extensions,instance,system,cap,count,names);
}
XrResult XRAPI_CALL xrCreateVulkanDeviceKHR(XrInstance instance,const XrVulkanDeviceCreateInfoKHR* info,
                                          VkDevice* device,VkResult* status){
    bool timeline=false;
    auto result=psvrp_quad::createVkDevice(state->next.createDevice,instance,info,device,status,timeline);
    if(XR_SUCCEEDED(result) && device && status && *status==VK_SUCCESS){
        std::lock_guard guard(state->mutex);
        state->timelineDevice=timeline?*device:nullptr;
    }
    return result;
}
XrResult XRAPI_CALL xrCreateSession(XrInstance instance,const XrSessionCreateInfo* info,XrSession* session) {
    auto result=state->next.xrCreateSession(instance,info,session);
    if(XR_FAILED(result))return result;
    auto* binding=static_cast<const XrBaseInStructure*>(info->next);
    for(;binding;binding=binding->next) {
        if(binding->type==XR_TYPE_GRAPHICS_BINDING_D3D11_KHR ||
           binding->type==XR_TYPE_GRAPHICS_BINDING_D3D12_KHR ||
           binding->type==XR_TYPE_GRAPHICS_BINDING_VULKAN_KHR) break;
    }
    if(!binding)return result;
    try {
        std::lock_guard guard(state->mutex);
        auto& entry=state->sessions[*session];
        if(binding->type==XR_TYPE_GRAPHICS_BINDING_D3D11_KHR){
            entry.dx11=reinterpret_cast<const XrGraphicsBindingD3D11KHR*>(binding)->device;
        }else if(binding->type==XR_TYPE_GRAPHICS_BINDING_D3D12_KHR){
            entry.api=Api::dx12;
            entry.dx=*reinterpret_cast<const XrGraphicsBindingD3D12KHR*>(binding);
            entry.dx.next=nullptr;
        }else if(binding->type==XR_TYPE_GRAPHICS_BINDING_VULKAN_KHR){
            entry.api=Api::vulkan;
            entry.vk=*reinterpret_cast<const XrGraphicsBindingVulkanKHR*>(binding);
            entry.vk.next=nullptr;
            entry.timeline=state->timelineDevice==entry.vk.device;
        }
    } catch(...) {
        state->next.xrDestroySession(*session);
        throw;
    }
    return result;
}

XrResult XRAPI_CALL xrDestroySession(XrSession session) {
    std::shared_ptr<psvrp_quad::Source> source;
    {
        std::lock_guard guard(state->mutex);
        auto it=state->sessions.find(session);
        if(it!=state->sessions.end()){
            const auto& s=it->second;
            source=s.source;
            state->retire(session);
            if(state->trace && (s.published || s.fallback))
                state->trace.log("session published=%llu changes_left=%llu changes_right=%llu fallback=%llu",
                                 s.published,s.changes[0],s.changes[1],s.fallback);
        }
    }
    if(source)source->drain();
    auto result=state->next.xrDestroySession(session);
    if (XR_SUCCEEDED(result)) {
        {
            std::lock_guard guard(state->eyeMutex);
            state->eyes.clearSession(session);
        }
        std::lock_guard guard(state->mutex);
        state->sessions.erase(session);
        std::erase_if(state->chains,[session](const auto& it){return it.second.session==session;});
    }
    return result;
}

constexpr auto combinedEye=XR_REFERENCE_SPACE_TYPE_COMBINED_EYE_VARJO;

XrResult XRAPI_CALL xrGetReferenceSpaceBoundsRect(XrSession session,XrReferenceSpaceType type,
                                                 XrExtent2Df* bounds) {
    auto fn=state->next.xrGetReferenceSpaceBoundsRect;
    if(type!=combinedEye)return fn(session,type,bounds);
    if(!bounds)return XR_ERROR_VALIDATION_FAILURE;
    auto result=fn(session,XR_REFERENCE_SPACE_TYPE_VIEW,bounds);
    if(XR_FAILED(result))return result;
    *bounds={};
    return XR_SPACE_BOUNDS_UNAVAILABLE;
}

XrResult XRAPI_CALL xrEnumerateReferenceSpaces(XrSession session,uint32_t cap,
                                               uint32_t* count,XrReferenceSpaceType* types) {
    if(!count || (cap && !types))return XR_ERROR_VALIDATION_FAILURE;
    auto fn=state->next.xrEnumerateReferenceSpaces;
    uint32_t n=0;
    auto result=fn(session,0,&n,nullptr);
    if(XR_FAILED(result))return result;
    std::vector<XrReferenceSpaceType> supported(n);
    result=fn(session,n,&n,supported.data());
    if(XR_FAILED(result))return result;
    if(std::find(supported.begin(),supported.end(),combinedEye)==supported.end())
        supported.push_back(combinedEye);
    *count=uint32_t(supported.size());
    if(!cap)return result;
    if(cap<*count)return XR_ERROR_SIZE_INSUFFICIENT;
    std::copy(supported.begin(),supported.end(),types);
    return result;
}

XrResult XRAPI_CALL xrCreateReferenceSpace(XrSession session,const XrReferenceSpaceCreateInfo* info,
                                          XrSpace* space) {
    auto create=state->next.xrCreateReferenceSpace;
    if(!info || info->referenceSpaceType!=combinedEye)return create(session,info,space);
    auto view=*info;
    view.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_VIEW;
    auto result=create(session,&view,space);
    if(XR_SUCCEEDED(result))try {
        std::lock_guard guard(state->eyeMutex);
        state->eyes.add(session,*space,view.poseInReferenceSpace);
    } catch(...) {
        state->next.xrDestroySpace(*space);
        throw;
    }
    return result;
}

XrResult XRAPI_CALL xrDestroySpace(XrSpace space) {
    auto result=state->next.xrDestroySpace(space);
    if(XR_SUCCEEDED(result)){
        std::lock_guard guard(state->eyeMutex);
        state->eyes.remove(space);
    }
    return result;
}

XrResult XRAPI_CALL xrLocateSpace(XrSpace space,XrSpace base,XrTime time,XrSpaceLocation* location) {
    auto result=state->next.xrLocateSpace(space,base,time,location);
    if(XR_FAILED(result))return result;
    std::lock_guard guard(state->eyeMutex);
    auto eye=state->eyes.find(space),relative=state->eyes.find(base);
    if(!eye && !relative)return result;
    state->eyes.locate(eye,relative,state->bridge.renderingGaze(time),location->locationFlags,location->pose);
    // Head velocity is not eye velocity. Leave unrelated output chains alone.
    for(auto p=static_cast<XrBaseOutStructure*>(location->next);p;p=p->next)
        if(p->type==XR_TYPE_SPACE_VELOCITY)reinterpret_cast<XrSpaceVelocity*>(p)->velocityFlags=0;
    return result;
}

// OpenXR 1.1 and XR_KHR_locate_spaces share the same structures. Only
// expose the entry points actually available from the downstream runtime.
template<bool khr>
XrResult XRAPI_CALL locateMany(XrSession session,const XrSpacesLocateInfo* info,XrSpaceLocations* out) {
    auto fn=khr?state->next.xrLocateSpacesKHR:state->next.xrLocateSpaces;
    auto result=fn(session,info,out);
    if(XR_FAILED(result))return result;
    std::lock_guard guard(state->eyeMutex);
    const auto base=state->eyes.find(info->baseSpace);
    XrSpaceVelocities* velocities=nullptr;
    for(auto p=static_cast<XrBaseOutStructure*>(out->next);p;p=p->next)
        if(p->type==XR_TYPE_SPACE_VELOCITIES)velocities=reinterpret_cast<XrSpaceVelocities*>(p);
    std::optional<psvrp_quad::Gaze> sample;
    for(uint32_t i=0;i<info->spaceCount;++i){
        auto eye=state->eyes.find(info->spaces[i]);
        if(!eye && !base)continue;
        auto& location=out->locations[i];
        if(!sample)sample=state->bridge.renderingGaze(info->time);
        state->eyes.locate(eye,base,*sample,location.locationFlags,location.pose);
        if(velocities && i<velocities->velocityCount)velocities->velocities[i].velocityFlags=0;
    }
    return result;
}
XrResult XRAPI_CALL xrLocateSpaces(XrSession session,const XrSpacesLocateInfo* info,XrSpaceLocations* out) {
    return locateMany<false>(session,info,out);
}
XrResult XRAPI_CALL xrLocateSpacesKHR(XrSession session,const XrSpacesLocateInfo* info,XrSpaceLocations* out) {
    return locateMany<true>(session,info,out);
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
        auto& s=state->sessions.at(session);
        s.active=true;
        if(s.dx11)state->bridge.prepareRead(s.dx11);
        s.prepare(state->bridge.owner());
        state->trace.log("graphics=%s copy=%d",s.api==Api::dx12?"D3D12":s.api==Api::vulkan?"Vulkan":"D3D11",int(bool(s.source)));
        s.published=s.fallback=0;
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
        if (state->active(session)) {
            state->retire(session);
            state->sessions.at(session).active=false;
        }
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
        state->bridge.locate(info->displayTime,follow,views,session);
    }
    return result;
}

DXGI_FORMAT colorFormat(Api api,int64_t value) {
    if(api==Api::vulkan){
        switch(value){
        case VK_FORMAT_R8G8B8A8_UNORM:return DXGI_FORMAT_R8G8B8A8_UNORM;
        case VK_FORMAT_R8G8B8A8_SRGB:return DXGI_FORMAT_R8G8B8A8_UNORM_SRGB;
        case VK_FORMAT_B8G8R8A8_UNORM:return DXGI_FORMAT_B8G8R8A8_UNORM;
        case VK_FORMAT_B8G8R8A8_SRGB:return DXGI_FORMAT_B8G8R8A8_UNORM_SRGB;
        case VK_FORMAT_R16G16B16A16_SFLOAT:return DXGI_FORMAT_R16G16B16A16_FLOAT;
        default:return DXGI_FORMAT_UNKNOWN;
        }
    }
    switch(value) {
    case DXGI_FORMAT_R8G8B8A8_UNORM: case DXGI_FORMAT_R8G8B8A8_UNORM_SRGB:
    case DXGI_FORMAT_B8G8R8A8_UNORM: case DXGI_FORMAT_B8G8R8A8_UNORM_SRGB:
    case DXGI_FORMAT_R16G16B16A16_FLOAT:
        return DXGI_FORMAT(value);
    default:return DXGI_FORMAT_UNKNOWN;
    }
}

XrResult XRAPI_CALL xrCreateSwapchain(XrSession session,const XrSwapchainCreateInfo* info,XrSwapchain* chain) {
    if(!info || !(info->usageFlags&XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT) ||
       (info->createFlags&XR_SWAPCHAIN_CREATE_PROTECTED_CONTENT_BIT) || info->sampleCount!=1 ||
       info->arraySize!=1 || info->faceCount!=1 || info->mipCount!=1)
        return state->next.xrCreateSwapchain(session,info,chain);
    Chain c{session,info->width,info->height};
    auto request=*info;
    {
        std::lock_guard guard(state->mutex);
        auto it=state->sessions.find(session);
        if(it!=state->sessions.end()){
            c.api=it->second.api;
            c.format=colorFormat(c.api,info->format);
            auto g=state->bridge.dimensions();
            auto matches=[&](psvrp_quad::Size size){return size.width==c.width && size.height==c.height;};
            c.candidate=c.api!=Api::dx11 && c.format && (matches(g.detail) || matches(g.strip()));
            if(c.candidate)request.usageFlags|=XR_SWAPCHAIN_USAGE_TRANSFER_SRC_BIT;
        }
    }
    auto result=state->next.xrCreateSwapchain(session,&request,chain);
    if(XR_FAILED(result) && request.usageFlags!=info->usageFlags) {
        c.candidate=false;
        result=state->next.xrCreateSwapchain(session,info,chain);
    }
    state->trace.log("xrCreateSwapchain size=%ux%u samples=%u array=%u format=%lld result=%d candidate=%d",
        c.width,c.height,info->sampleCount,info->arraySize,info->format,int(result),int(c.candidate));
    if(XR_SUCCEEDED(result))try {
        std::lock_guard guard(state->mutex);
        if(auto it=state->sessions.find(session);it!=state->sessions.end()){
            if(c.candidate && it->second.active)it->second.prepare(state->bridge.owner());
            state->chains.emplace(*chain,std::move(c));
        }
    } catch(...) {
        state->next.xrDestroySwapchain(*chain);
        throw;
    }
    return result;
}

XrResult XRAPI_CALL xrDestroySwapchain(XrSwapchain chain) {
    std::shared_ptr<psvrp_quad::Source> source;
    XrSession session{};
    {
        std::lock_guard guard(state->mutex);
        if(auto it=state->chains.find(chain);it!=state->chains.end()){
            state->retire(it->second);
            if(it->second.candidate){
                session=it->second.session;
                source=state->sessions.at(session).source;
            }
        }
    }
    if(source)source->drain();
    auto result=state->next.xrDestroySwapchain(chain);
    if (XR_SUCCEEDED(result)) {
        std::lock_guard guard(state->mutex);
        state->chains.erase(chain);
        // A swapchain rebuild can change both layout and format. A new key
        // prevents either peer from reusing slots with the old dimensions.
        if(session && std::none_of(state->chains.begin(),state->chains.end(),[session](const auto& it){
            return it.second.session==session && it.second.candidate;
        })){
            auto& app=state->sessions.at(session);
            app.source.reset();
            app.attempted=false;
        }
    }
    return result;
}

XrResult XRAPI_CALL xrEnumerateSwapchainImages(XrSwapchain chain,uint32_t cap,uint32_t* count,
                                              XrSwapchainImageBaseHeader* images) {
    auto result=state->next.xrEnumerateSwapchainImages(chain,cap,count,images);
    if (XR_SUCCEEDED(result) && cap && count && *count && *count<=cap && images) {
        std::lock_guard guard(state->mutex);
        if(auto it=state->chains.find(chain);it!=state->chains.end()) {
            auto& c=it->second;
            c.images.resize(*count);
            for(uint32_t i=0;i<*count;i++){
                if(c.api==Api::dx11 && images->type==XR_TYPE_SWAPCHAIN_IMAGE_D3D11_KHR)
                    c.images[i]=reinterpret_cast<uint64_t>(reinterpret_cast<XrSwapchainImageD3D11KHR*>(images)[i].texture);
                else if(c.api==Api::dx12 && images->type==XR_TYPE_SWAPCHAIN_IMAGE_D3D12_KHR)
                    c.images[i]=reinterpret_cast<uint64_t>(reinterpret_cast<XrSwapchainImageD3D12KHR*>(images)[i].texture);
                else if(c.api==Api::vulkan && images->type==XR_TYPE_SWAPCHAIN_IMAGE_VULKAN_KHR)
                    c.images[i]=reinterpret_cast<uint64_t>(reinterpret_cast<XrSwapchainImageVulkanKHR*>(images)[i].image);
                else c.images[i]=0;
            }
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
                if (sc.released==index) {sc.released=UINT32_MAX;sc.picture.reset();}
                if(auto image=sc.image(index);sc.publishedDirect && image &&
                   !state->bridge.reclaim(reinterpret_cast<ID3D11Texture2D*>(image)))return XR_ERROR_RUNTIME_FAILURE;
            }
        }
    }
    return result;
}

XrResult XRAPI_CALL xrReleaseSwapchainImage(XrSwapchain chain,const XrSwapchainImageReleaseInfo* info) {
    psvrp_quad::Picture picture;
    {
        std::lock_guard guard(state->mutex);
        auto it=state->chains.find(chain);
        if(it!=state->chains.end()){
            auto& c=it->second;
            if(c.waited && c.candidate && state->active(c.session) && state->sessions.at(c.session).source) {
                const auto g=state->bridge.dimensions();
                const bool packed=c.width==g.strip().width;
                auto& source=*state->sessions.at(c.session).source;
                picture=source.capture(c.image(c.acquired.front()),c.format,packed?g.left(2):0,
                                       g.detail.width*(packed?2:1),g.detail.height);
            }
        }
    }
    auto result=state->next.xrReleaseSwapchainImage(chain,info);
    if (XR_SUCCEEDED(result)) {
        std::lock_guard guard(state->mutex);
        if (auto it=state->chains.find(chain);it!=state->chains.end()) {
            auto& sc=it->second;
            if (sc.waited) {
                sc.picture=std::move(picture);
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
    psvrp_quad::CopyFrame frame{};
    // Another thread can release a new image while SteamVR processes this
    // submission. Pin both slots until their read fence values are recorded.
    psvrp_quad::Picture pins[2];
    std::shared_ptr<psvrp_quad::Source> pending;
    {
        std::lock_guard guard(state->mutex);
        bool ok=state->submit(session,info->displayTime,projection->views,frame,pins);
        if(ok && frame.session)pending=state->sessions.at(session).source;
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
    if(pending){
        std::lock_guard guard(state->mutex);
        bool safe=state->bridge.endCopy(frame);
        pending->finish(frame,safe);
    }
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
    if (state->enabled) {
        QUAD_COMMANDS(INTERCEPT)
        if(state->foveated){
            EYE_COMMANDS(INTERCEPT)
            if(state->next.xrLocateSpaces){INTERCEPT(xrLocateSpaces)}
            if(state->next.xrLocateSpacesKHR){INTERCEPT(xrLocateSpacesKHR)}
        }
        if(state->next.extensions){INTERCEPT(xrGetVulkanDeviceExtensionsKHR)}
        if(state->next.createDevice){INTERCEPT(xrCreateVulkanDeviceKHR)}
    }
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
    bool wantsQuad=false,wantsFoveation=false,d3d11=false,d3d12=false,vk=false,vk2=false;
    std::vector<const char*> pass;
    for (uint32_t i=0;i<info->enabledExtensionCount;++i) {
        auto name=info->enabledExtensionNames[i];
        if (!std::strcmp(name,XR_VARJO_QUAD_VIEWS_EXTENSION_NAME)) wantsQuad=true;
        else if (!std::strcmp(name,XR_VARJO_FOVEATED_RENDERING_EXTENSION_NAME)) wantsFoveation=true;
        else {
            if (!std::strcmp(name,XR_KHR_D3D11_ENABLE_EXTENSION_NAME)) d3d11=true;
            if (!std::strcmp(name,XR_KHR_D3D12_ENABLE_EXTENSION_NAME)) d3d12=true;
            if (!std::strcmp(name,XR_KHR_VULKAN_ENABLE_EXTENSION_NAME)) vk=true;
            if (!std::strcmp(name,XR_KHR_VULKAN_ENABLE2_EXTENSION_NAME)) vk2=true;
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
    if (wantsQuad && (d3d11 || d3d12 || vk || vk2)) {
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
        if(wantsFoveation){
            EYE_COMMANDS(RESOLVE)
            if(info->applicationInfo.apiVersion>=XR_MAKE_VERSION(1,1,0))
                next.get(*instance,"xrLocateSpaces",reinterpret_cast<PFN_xrVoidFunction*>(&next.xrLocateSpaces));
            if(std::any_of(pass.begin(),pass.end(),[](const char* name){
                return !std::strcmp(name,XR_KHR_LOCATE_SPACES_EXTENSION_NAME);
            }))next.get(*instance,"xrLocateSpacesKHR",reinterpret_cast<PFN_xrVoidFunction*>(&next.xrLocateSpacesKHR));
        }
#undef RESOLVE
        if(vk)next.get(*instance,"xrGetVulkanDeviceExtensionsKHR",reinterpret_cast<PFN_xrVoidFunction*>(&next.extensions));
        if(vk2)next.get(*instance,"xrCreateVulkanDeviceKHR",reinterpret_cast<PFN_xrVoidFunction*>(&next.createDevice));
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
