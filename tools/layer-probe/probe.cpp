#include "renderer.hpp"
#include "chart.hpp"
#include <atomic>
#include <thread>

#define LOG(...) __android_log_print(ANDROID_LOG_INFO,"LayerProbe",__VA_ARGS__)

namespace {
std::atomic<int> requested{-1};
enum Kind { Baked, Projection, Quads, Solo };
struct Case {
    const char* label;
    int width, height;
    Kind kind;
};
constexpr Case cases[] = {
    {"baked960",960,888,Baked}, {"proj960",960,888,Projection},
    {"baked2592",2592,2400,Baked}, {"proj2592",2592,2400,Projection},
    {"baked3840",3840,3552,Baked}, {"proj3840",3840,3552,Projection},
    {"quad960",960,888,Quads}, {"quad3840",3840,3552,Quads},
    {"solo",1536,1536,Solo},
    {"split2592",2592,2400,Projection}, {"reversed2592",2592,2400,Projection},
    {"split960",960,888,Projection},
    {"motion2592",2592,2400,Projection},
    {"motion3840",3840,3552,Projection},
};
constexpr int inset=1536;
constexpr float half=0.2617993878f; // radians
constexpr XrFovf narrow{-half,half,half,-half};

struct Probe {
    XrInstance xr{};
    XrSession session{};
    XrSpace local{};
    Renderer renderer;
    PFN_xrGetRecommendedLayerResolutionMETA hint{};

    ~Probe() {
        if (local) xrDestroySpace(local);
        renderer.close(session);
        if (xr) xrDestroyInstance(xr);
    }
    void start(JavaVM* vm,jobject activity) {
        XrLoaderInitInfoAndroidKHR loader{XR_TYPE_LOADER_INIT_INFO_ANDROID_KHR,nullptr,vm,activity};
        CHECK(XR_PROC(XR_NULL_HANDLE,xrInitializeLoaderKHR)(
            reinterpret_cast<const XrLoaderInitInfoBaseHeaderKHR*>(&loader)));
        uint32_t n=0;
        CHECK(xrEnumerateInstanceExtensionProperties(nullptr,0,&n,nullptr));
        std::vector<XrExtensionProperties> ext(n,{XR_TYPE_EXTENSION_PROPERTIES});
        CHECK(xrEnumerateInstanceExtensionProperties(nullptr,n,&n,ext.data()));
        const char* names[]={XR_KHR_ANDROID_CREATE_INSTANCE_EXTENSION_NAME,XR_KHR_VULKAN_ENABLE2_EXTENSION_NAME,
                             XR_META_RECOMMENDED_LAYER_RESOLUTION_EXTENSION_NAME};
        XrInstanceCreateInfoAndroidKHR android{XR_TYPE_INSTANCE_CREATE_INFO_ANDROID_KHR,nullptr,vm,activity};
        XrInstanceCreateInfo ci{XR_TYPE_INSTANCE_CREATE_INFO,&android};
        strcpy(ci.applicationInfo.applicationName,"PSVRP Layer Probe");
        ci.applicationInfo.apiVersion=XR_MAKE_VERSION(1,0,34);
        ci.enabledExtensionCount=2;
        ci.enabledExtensionNames=names;
        for (const auto& e:ext)
            if (strcmp(names[2],e.extensionName)==0) ci.enabledExtensionCount=3;
        CHECK(xrCreateInstance(&ci,&xr));
        if (ci.enabledExtensionCount==3) hint=XR_PROC(xr,xrGetRecommendedLayerResolutionMETA);
        XrInstanceProperties info{XR_TYPE_INSTANCE_PROPERTIES};
        CHECK(xrGetInstanceProperties(xr,&info));
        LOG("runtime=%s %u.%u.%u",info.runtimeName,XR_VERSION_MAJOR(info.runtimeVersion),
            XR_VERSION_MINOR(info.runtimeVersion),XR_VERSION_PATCH(info.runtimeVersion));
        XrSystemGetInfo sys{XR_TYPE_SYSTEM_GET_INFO,nullptr,XR_FORM_FACTOR_HEAD_MOUNTED_DISPLAY};
        XrSystemId system{};
        CHECK(xrGetSystem(xr,&sys,&system));
        const auto binding=renderer.init(xr,system,false);
        XrSessionCreateInfo sc{XR_TYPE_SESSION_CREATE_INFO,&binding,0,system};
        CHECK(xrCreateSession(xr,&sc,&session));
        XrReferenceSpaceCreateInfo space{XR_TYPE_REFERENCE_SPACE_CREATE_INFO,nullptr,XR_REFERENCE_SPACE_TYPE_LOCAL,identity};
        CHECK(xrCreateReferenceSpace(session,&space,&local));
        CHECK(xrEnumerateSwapchainFormats(session,0,&n,nullptr));
        std::vector<int64_t> formats(n);
        CHECK(xrEnumerateSwapchainFormats(session,n,&n,formats.data()));
        for (VkFormat f:{VK_FORMAT_R8G8B8A8_UNORM,VK_FORMAT_B8G8R8A8_UNORM}) {
            for (auto available:formats) if (available==f) {
                Chart chart(binding,f);
                loop(chart);
                return;
            }
        }
        throw std::runtime_error("No supported color format");
    }

    void loop(Chart& chart) {
        bool running=false;
        XrSessionState state=XR_SESSION_STATE_UNKNOWN;
        int mode=-1,frames=0;
        int64_t changed=nowNs(),report=0;
        std::unique_ptr<Sheet> wide,center;
        for (;;) {
            XrEventDataBuffer event{XR_TYPE_EVENT_DATA_BUFFER};
            for (;;) {
                auto result=xrPollEvent(xr,&event);
                if (result==XR_EVENT_UNAVAILABLE) break;
                CHECK(result);
                if (event.type==XR_TYPE_EVENT_DATA_INSTANCE_LOSS_PENDING) return;
                if (event.type==XR_TYPE_EVENT_DATA_SESSION_STATE_CHANGED) {
                    state=reinterpret_cast<XrEventDataSessionStateChanged*>(&event)->state;
                    LOG("state=%d",state);
                    if (state==XR_SESSION_STATE_READY) {
                        XrSessionBeginInfo bi{XR_TYPE_SESSION_BEGIN_INFO,nullptr,stereo};
                        CHECK(xrBeginSession(session,&bi));
                        running=true;
                    }
                    if (state==XR_SESSION_STATE_STOPPING) {
                        CHECK(xrEndSession(session));
                        return;
                    }
                    if (state==XR_SESSION_STATE_EXITING || state==XR_SESSION_STATE_LOSS_PENDING) return;
                }
                event={XR_TYPE_EVENT_DATA_BUFFER};
            }
            int next=requested.load();
            auto elapsed=nowNs()-changed;
            if (next==-1) next=mode<0 ? 0 : mode+(elapsed>=8000000000LL);
            if (next<0 || next>=int(std::size(cases)) || elapsed>90000000000LL) return;
            if (!running) {
                std::this_thread::sleep_for(std::chrono::milliseconds(10));
                continue;
            }
            const auto& test=cases[next];
            if (mode!=next) {
                if (!wide || test.width!=cases[mode].width || test.height!=cases[mode].height) {
                    wide.reset();
                    wide=std::make_unique<Sheet>(chart,session,test.width,test.height);
                }
                if (test.kind==Projection || test.kind==Quads) {
                    if (!center) center=std::make_unique<Sheet>(chart,session,inset,inset);
                }
                mode=next;
                changed=nowNs();
                frames=0;
                LOG("BEGIN mode=%d %s wide=%dx%d",mode,test.label,test.width,test.height);
            }
            XrFrameWaitInfo wait{XR_TYPE_FRAME_WAIT_INFO};
            XrFrameState frame{XR_TYPE_FRAME_STATE};
            CHECK(xrWaitFrame(session,&wait,&frame));
            XrFrameBeginInfo begin{XR_TYPE_FRAME_BEGIN_INFO};
            CHECK(xrBeginFrame(session,&begin));
            const auto time=frame.predictedDisplayTime;
            const XrCompositionLayerBaseHeader* layers[3]{};
            XrFrameEndInfo end{XR_TYPE_FRAME_END_INFO,nullptr,time,XR_ENVIRONMENT_BLEND_MODE_OPAQUE,0,layers};
            XrViewLocateInfo locate{XR_TYPE_VIEW_LOCATE_INFO,nullptr,stereo,time,local};
            XrViewState vs{XR_TYPE_VIEW_STATE};
            XrView eyes[2]{{XR_TYPE_VIEW},{XR_TYPE_VIEW}};
            uint32_t count=0;
            if (frame.shouldRender) CHECK(xrLocateViews(session,&locate,&vs,2,&count,eyes));
            if (count!=2 || !(vs.viewStateFlags&XR_VIEW_STATE_ORIENTATION_VALID_BIT)) {
                CHECK(xrEndFrame(session,&end));
                continue;
            }
            XrFovf fovs[2]{eyes[0].fov,eyes[1].fov};
            if (test.kind==Solo) fovs[0]=fovs[1]=narrow;
            XrFovf detail[2]{narrow,narrow};
            wide->draw(fovs,(test.kind==Baked || test.kind==Solo || mode>=9)?1:0,mode,frames);
            if (test.kind==Projection || test.kind==Quads) center->draw(detail,2,mode,frames);
            XrCompositionLayerProjectionView baseViews[2],detailViews[2];
            XrCompositionLayerQuad quads[2];
            constexpr auto alpha=XR_COMPOSITION_LAYER_BLEND_TEXTURE_SOURCE_ALPHA_BIT;
            XrCompositionLayerProjection base{XR_TYPE_COMPOSITION_LAYER_PROJECTION,nullptr,0,local,2,baseViews};
            XrCompositionLayerProjection focus{XR_TYPE_COMPOSITION_LAYER_PROJECTION,nullptr,alpha,local,2,detailViews};
            layers[end.layerCount++]=reinterpret_cast<const XrCompositionLayerBaseHeader*>(&base);
            if (test.kind==Projection) layers[end.layerCount++]=reinterpret_cast<const XrCompositionLayerBaseHeader*>(&focus);
            for (uint32_t i=0;i<2;i++) {
                auto pose=eyes[i].pose;
                baseViews[i]={XR_TYPE_COMPOSITION_LAYER_PROJECTION_VIEW,nullptr,pose,fovs[i],
                              {wide->swap,{{0,0},{test.width,test.height}},i}};
                if (test.kind!=Projection && test.kind!=Quads) continue;
                XrSwapchainSubImage image{center->swap,{{0,0},{inset,inset}},i};
                detailViews[i]={XR_TYPE_COMPOSITION_LAYER_PROJECTION_VIEW,nullptr,pose,narrow,image};
                if (test.kind==Quads) {
                    constexpr float distance=10;
                    float side=2*distance*std::tan(half);
                    auto delta=rotate(pose.orientation,{0,0,-distance});
                    pose.position.x+=delta.x;
                    pose.position.y+=delta.y;
                    pose.position.z+=delta.z;
                    quads[i]={XR_TYPE_COMPOSITION_LAYER_QUAD,nullptr,alpha,local,
                              i?XR_EYE_VISIBILITY_RIGHT:XR_EYE_VISIBILITY_LEFT,image,pose,{side,side}};
                    layers[end.layerCount++]=reinterpret_cast<const XrCompositionLayerBaseHeader*>(&quads[i]);
                }
            }
            if (frames==0) {
                LOG("FOV %f %f %f %f",fovs[0].angleLeft,fovs[0].angleRight,fovs[0].angleUp,fovs[0].angleDown);
                if (hint) for (uint32_t i=0;i<end.layerCount;i++) {
                    XrRecommendedLayerResolutionGetInfoMETA request{XR_TYPE_RECOMMENDED_LAYER_RESOLUTION_GET_INFO_META,nullptr,layers[i],time};
                    XrRecommendedLayerResolutionMETA answer{XR_TYPE_RECOMMENDED_LAYER_RESOLUTION_META};
                    auto result=hint(session,&request,&answer);
                    LOG("hint layer=%u result=%d valid=%d size=%dx%d",i,result,answer.isValid,
                        answer.recommendedImageDimensions.width,answer.recommendedImageDimensions.height);
                }
            }
            CHECK(xrEndFrame(session,&end));
            ++frames;
            if (frames==1 || nowNs()-report>1000000000LL) {
                LOG("PHASE mode=%d %s frames=%d layers=%u focused=%d",mode,test.label,frames,end.layerCount,state==XR_SESSION_STATE_FOCUSED);
                report=nowNs();
            }
        }
    }
};
} // namespace

extern "C" JNIEXPORT void JNICALL Java_dev_svr2k_layerprobe_MainActivity_select(JNIEnv*,jobject,jint mode) {
    requested.store(mode);
}

extern "C" JNIEXPORT void JNICALL Java_dev_svr2k_layerprobe_MainActivity_runProbe(JNIEnv* env,jobject activity) {
    JavaVM* vm{};
    env->GetJavaVM(&vm);
    auto ref=env->NewGlobalRef(activity);
    try { Probe{}.start(vm,ref); }
    catch (const std::exception& e) { LOG("ERROR %s",e.what()); }
    env->DeleteGlobalRef(ref);
    LOG("done");
}
