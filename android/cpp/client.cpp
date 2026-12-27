#include "renderer.hpp"
#include "gaze.hpp"
#include <android/native_window_jni.h>
#include <cmath>
#include <unistd.h>

namespace {
struct Bridge final : Receiver {
    JNIEnv* env;
    jobject activity;
    jmethodID open,stop,fetch,input,optics,closed,decoding,first,eyePermission,xrFocus;
    jfloatArray meta,sample;
    static constexpr int metaCount=sizeof(Meta)/sizeof(float);

    Bridge(JNIEnv* e,jobject a):env(e),activity(a) {
        auto c=env->GetObjectClass(a);
        auto method=[&](const char* name,const char* signature) {
            auto id=env->GetMethodID(c,name,signature);
            require(id!=nullptr,name);
            return id;
        };
        open=method("openDecoder","(Landroid/view/Surface;)V");
        stop=method("closeDecoder","()V");
        fetch=method("latch","(J[F)V");
        input=method("tracking","(JJ[F)Z");
        optics=method("optics","([F)V");
        closed=method("stopping","()Z");
        decoding=method("decoding90Hz","()Z");
        first=method("firstFrame","()V");
        eyePermission=method("eyePermission","()Z");
        xrFocus=method("xrFocus","(Z)V");
        meta=env->NewFloatArray(metaCount);
        sample=env->NewFloatArray(11);
        check();
    }

    void check() { require(!env->ExceptionCheck(),"Android callback failed"); }
    bool decoding90Hz() override {
        bool active=env->CallBooleanMethod(activity,decoding);
        check();
        return active;
    }
    bool stopping() {
        bool value=env->CallBooleanMethod(activity,closed);
        check();
        return value;
    }
    void start(ANativeWindow* window) override {
        jobject surface=ANativeWindow_toSurface(env,window);
        require(surface!=nullptr,"Cannot create decoder Surface");
        env->CallVoidMethod(activity,open,surface);
        env->DeleteLocalRef(surface);
        check();
    }
    void latch(int64_t pts,Meta& dest) override {
        env->CallVoidMethod(activity,fetch,jlong(pts),meta);
        check();
        float values[metaCount];
        env->GetFloatArrayRegion(meta,0,metaCount,values);
        check();
        memcpy(&dest,values,sizeof(dest));
    }
    bool eyeAllowed() {
        bool allowed=env->CallBooleanMethod(activity,eyePermission);
        check();
        return allowed;
    }
    bool publish(int64_t time,const XrPosef& pose,int64_t sensorNs,XrQuaternionf gaze) {
        const auto p=pose.position;
        const auto q=pose.orientation;
        float norm=q.x*q.x+q.y*q.y+q.z*q.z+q.w*q.w;
        if (!(norm>=.98f && norm<=1.02f && std::abs(p.x)<10000.f &&
              std::abs(p.y)<10000.f && std::abs(p.z)<10000.f)) return false;
        const float k=1.f/std::sqrt(norm);
        float values[]={p.x,p.y,p.z,q.x*k,q.y*k,q.z*k,q.w*k,gaze.x,gaze.y,gaze.z,gaze.w};
        env->SetFloatArrayRegion(sample,0,11,values);
        check();
        bool validEye=env->CallBooleanMethod(activity,input,jlong(time),jlong(sensorNs),sample);
        check();
        return validEye;
    }
    void publishOptics(const XrView (&views)[2]) {
        float values[22];
        for (int i=0;i<2;i++) {
            auto f=views[i].fov;
            auto p=views[i].pose.position;
            auto q=views[i].pose.orientation;
            float eye[]={tanf(f.angleLeft),tanf(f.angleRight),tanf(f.angleUp),tanf(f.angleDown),
                         p.x,p.y,p.z,q.x,q.y,q.z,q.w};
            memcpy(values+i*11,eye,sizeof(eye));
        }
        auto data=env->NewFloatArray(22);
        check();
        env->SetFloatArrayRegion(data,0,22,values);
        check();
        env->CallVoidMethod(activity,optics,data);
        env->DeleteLocalRef(data);
        check();
    }
    void close() {
        jthrowable prior=env->ExceptionOccurred();
        if (prior) env->ExceptionClear();
        env->CallVoidMethod(activity,stop);
        if (prior) {
            if (env->ExceptionCheck()) env->ExceptionClear();
            env->Throw(prior);
        }
    }
};

struct Client {
    Bridge bridge;
    XrInstance xr{};
    XrSession session{};
    XrSpace world{},head{};
    Renderer renderer;
    Gaze gaze;
    int gazeSamples=0,gazeTimed=0;
    PFN_xrConvertTimespecTimeToTimeKHR xrTime{};
    PFN_xrConvertTimeToTimespecTimeKHR monotonic{};
    XrEnvironmentBlendMode blend=XR_ENVIRONMENT_BLEND_MODE_OPAQUE;
    bool running=false,focused=false,refresh=false,localFloor=false;
    Client(JNIEnv* env,jobject activity):bridge(env,activity) {}
    ~Client() {
        bridge.close();
        gaze.close();
        if (head) xrDestroySpace(head);
        if (world) xrDestroySpace(world);
        renderer.close(session);
        if (xr) xrDestroyInstance(xr);
    }
    void init(bool probe,bool allowGaze,const VideoLayout& video) {
        JavaVM* vm=nullptr;
        bridge.env->GetJavaVM(&vm);
        XrLoaderInitInfoAndroidKHR loader{XR_TYPE_LOADER_INIT_INFO_ANDROID_KHR,nullptr,vm,bridge.activity};
        CHECK(XR_PROC(XR_NULL_HANDLE,xrInitializeLoaderKHR)(
            reinterpret_cast<const XrLoaderInitInfoBaseHeaderKHR*>(&loader)));
        uint32_t n=0;
        CHECK(xrEnumerateInstanceExtensionProperties(nullptr,0,&n,nullptr));
        std::vector<XrExtensionProperties> list(n,{XR_TYPE_EXTENSION_PROPERTIES});
        CHECK(xrEnumerateInstanceExtensionProperties(nullptr,n,&n,list.data()));
        std::vector<const char*> extensions{
            XR_KHR_ANDROID_CREATE_INSTANCE_EXTENSION_NAME,XR_KHR_VULKAN_ENABLE2_EXTENSION_NAME,
            XR_KHR_CONVERT_TIMESPEC_TIME_EXTENSION_NAME
        };
        bool gazeExtension=false;
        for (const auto& ext:list) {
            if (allowGaze && !strcmp(ext.extensionName,XR_EXT_EYE_GAZE_INTERACTION_EXTENSION_NAME))
                gazeExtension=true;
            if (!strcmp(ext.extensionName,XR_EXT_LOCAL_FLOOR_EXTENSION_NAME)) {
                extensions.push_back(XR_EXT_LOCAL_FLOOR_EXTENSION_NAME);
                localFloor=true;
            }
            if (!strcmp(ext.extensionName,XR_FB_DISPLAY_REFRESH_RATE_EXTENSION_NAME)) {
                extensions.push_back(XR_FB_DISPLAY_REFRESH_RATE_EXTENSION_NAME);
                refresh=true;
            }
        }
        if (gazeExtension) extensions.push_back(XR_EXT_EYE_GAZE_INTERACTION_EXTENSION_NAME);
        XrInstanceCreateInfoAndroidKHR android{XR_TYPE_INSTANCE_CREATE_INFO_ANDROID_KHR,nullptr,vm,bridge.activity};
        XrInstanceCreateInfo ci{XR_TYPE_INSTANCE_CREATE_INFO,&android};
        strcpy(ci.applicationInfo.applicationName,"PICO SteamVR Pro");
        ci.applicationInfo.apiVersion=XR_MAKE_VERSION(1,0,34);
        ci.enabledExtensionCount=extensions.size();
        ci.enabledExtensionNames=extensions.data();
        XrResult result=xrCreateInstance(&ci,&xr);
        if (XR_FAILED(result) && gazeExtension) {
            WARN("XR rejected gaze extension result=%d, retrying without eye input",result);
            gazeExtension=false;
            --ci.enabledExtensionCount;
            xr=XR_NULL_HANDLE;
            result=xrCreateInstance(&ci,&xr);
        }
        CHECK(result);
        xrTime=XR_PROC(xr,xrConvertTimespecTimeToTimeKHR);
        monotonic=XR_PROC(xr,xrConvertTimeToTimespecTimeKHR);
        XrSystemGetInfo sys{XR_TYPE_SYSTEM_GET_INFO,nullptr,XR_FORM_FACTOR_HEAD_MOUNTED_DISPLAY};
        XrSystemId system{};
        CHECK(xrGetSystem(xr,&sys,&system));
        CHECK(xrEnumerateEnvironmentBlendModes(xr,system,stereo,0,&n,nullptr));
        require(n>0,"No XR blend mode");
        std::vector<XrEnvironmentBlendMode> modes(n);
        CHECK(xrEnumerateEnvironmentBlendModes(xr,system,stereo,n,&n,modes.data()));
        blend=modes.front();
        for (auto m:modes) if (m==XR_ENVIRONMENT_BLEND_MODE_OPAQUE) blend=m;
        auto binding=renderer.init(xr,system);
        XrSessionCreateInfo si{XR_TYPE_SESSION_CREATE_INFO,&binding};
        si.systemId=system;
        CHECK(xrCreateSession(xr,&si,&session));
        XrReferenceSpaceCreateInfo space{XR_TYPE_REFERENCE_SPACE_CREATE_INFO,nullptr,XR_REFERENCE_SPACE_TYPE_LOCAL,identity};
        CHECK(xrCreateReferenceSpace(session,&space,&world));
        space.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_VIEW;
        CHECK(xrCreateReferenceSpace(session,&space,&head));
        if (gazeExtension && bridge.eyeAllowed()) gaze.init(xr,system,session);
        renderer.setup(xr,system,session,bridge,video,3000,probe);
        INFO("XR ready LOCAL stereo %dx%d blend=%d gaze=%d",video.width,video.height,blend,gaze.active());
    }
    // Take only the vertical origin from PICO. Keep LOCAL's heading and X/Z,
    // and use the identical space for every sent pose and every rendered view.
    // Choose once before POS1 so outstanding video never changes coordinate systems.
    void selectFloor(XrTime time) {
        for (const auto type:{XR_REFERENCE_SPACE_TYPE_LOCAL_FLOOR_EXT,XR_REFERENCE_SPACE_TYPE_STAGE}) {
            if (type==XR_REFERENCE_SPACE_TYPE_LOCAL_FLOOR_EXT && !localFloor) continue;
            XrReferenceSpaceCreateInfo info{XR_TYPE_REFERENCE_SPACE_CREATE_INFO,nullptr,type,identity};
            XrSpace source{};
            if (xrCreateReferenceSpace(session,&info,&source)!=XR_SUCCESS) continue;
            XrSpaceLocation sample{XR_TYPE_SPACE_LOCATION};
            const auto result=xrLocateSpace(source,world,time,&sample);
            xrDestroySpace(source);
            const auto& q=sample.pose.orientation;
            const float y=sample.pose.position.y;
            if (result!=XR_SUCCESS || !valid(sample.locationFlags) ||
                !std::isfinite(y) || std::abs(y)>100.f || !(q.x*q.x+q.z*q.z<.0004f)) continue;
            info.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_LOCAL;
            info.poseInReferenceSpace.position.y=y;
            XrSpace shifted{};
            if (xrCreateReferenceSpace(session,&info,&shifted)!=XR_SUCCESS) continue;
            xrDestroySpace(world);
            world=shifted;
            INFO("XR floor source=%s localY=%.3f",type==XR_REFERENCE_SPACE_TYPE_STAGE?"STAGE":"LOCAL_FLOOR",y);
            return;
        }
        WARN("XR floor unavailable, retaining LOCAL origin");
    }
    bool events(bool projected) {
        for (;;) {
            XrEventDataBuffer event{XR_TYPE_EVENT_DATA_BUFFER};
            auto r=xrPollEvent(xr,&event);
            if (r==XR_EVENT_UNAVAILABLE) return true;
            CHECK(r);
            if (event.type==XR_TYPE_EVENT_DATA_INSTANCE_LOSS_PENDING) return false;
            if (event.type!=XR_TYPE_EVENT_DATA_SESSION_STATE_CHANGED) continue;
            auto state=reinterpret_cast<XrEventDataSessionStateChanged*>(&event)->state;
            INFO("XR state=%d",state);
            focused=state==XR_SESSION_STATE_FOCUSED;
            bridge.env->CallVoidMethod(bridge.activity,bridge.xrFocus,jboolean(focused));
            bridge.check();
            if (state==XR_SESSION_STATE_READY && !running) {
                XrSessionBeginInfo begin{XR_TYPE_SESSION_BEGIN_INFO,nullptr,stereo};
                CHECK(xrBeginSession(session,&begin));
                running=true;
            } else if (state==XR_SESSION_STATE_STOPPING && running) {
                CHECK(xrEndSession(session));
                running=false;
                // B3110 may transition STOPPING -> IDLE during startup. Once video
                // has been shown, sleep ends this connection before POS1 times out.
                if (projected) {
                    INFO("XR session stopped after video, closing stream");
                    return false;
                }
            } else if (state==XR_SESSION_STATE_EXITING || state==XR_SESSION_STATE_LOSS_PENDING) {
                return false;
            } else if (focused && running && refresh) {
                auto requested=XR_PROC(xr,xrRequestDisplayRefreshRateFB)(session,90.f);
                INFO("XR request90=%d",requested);
            }
        }
    }
    bool locate(XrSpace space,XrTime time,XrView (&views)[2]) {
        XrViewLocateInfo info{XR_TYPE_VIEW_LOCATE_INFO,nullptr,stereo,time,space};
        XrViewState state{XR_TYPE_VIEW_STATE};
        uint32_t n=0;
        CHECK(xrLocateViews(session,&info,&state,2,&n,views));
        constexpr auto both=XR_VIEW_STATE_POSITION_VALID_BIT|XR_VIEW_STATE_ORIENTATION_VALID_BIT;
        return n==2 && (state.viewStateFlags & both)==both;
    }
    // A runtime can omit the sample time even when the gaze pose is valid.
    // Convert when available, with no fatal error on unsupported timestamps.
    int64_t sensorNs(XrTime time) const {
        timespec ts{};
        if (time<=0 || monotonic(xr,time,&ts)!=XR_SUCCESS ||
            ts.tv_sec<0 || ts.tv_nsec<0 || ts.tv_nsec>=1000000000LL ||
            ts.tv_sec>(INT64_MAX-ts.tv_nsec)/1000000000LL) return 0;
        return ts.tv_sec*1000000000LL+ts.tv_nsec;
    }
    void pose(int predictionMs,XrTime display) {
        timespec now{};
        clock_gettime(CLOCK_MONOTONIC,&now);
        XrTime time{};
        CHECK(xrTime(xr,&now,&time));
        XrSpaceLocation sample{XR_TYPE_SPACE_LOCATION};
        auto get=[&](XrTime t) {
            return xrLocateSpace(head,world,t,&sample)==XR_SUCCESS && valid(sample.locationFlags);
        };
        if (get(time+predictionMs*1000000LL) || (predictionMs && get(time))) {
            Gaze::Sample eye{};
            if (focused && gaze.active() && bridge.eyeAllowed()) eye=gaze.sample(session,world,display,time);
            const auto measured=sensorNs(eye.measured);
            if (measured) ++gazeTimed;
            if (bridge.publish(now.tv_sec*1000000000LL+now.tv_nsec,sample.pose,measured,eye.direction))
                ++gazeSamples;
        }
    }
    int64_t displayNs(XrTime t) {
        timespec ts{};
        CHECK(monotonic(xr,t,&ts));
        return ts.tv_sec*1000000000LL+ts.tv_nsec;
    }
    void loop(int predictionMs) {
        int64_t last=0;
        int freshCount=0,videoCount=0,dualCount=0;
        bool pending=false,opticsSent=false;
        while (!bridge.stopping() && events(videoCount>0)) {
            if (!running) { usleep(5000); continue; }
            XrFrameState fs{XR_TYPE_FRAME_STATE};
            XrFrameWaitInfo wi{XR_TYPE_FRAME_WAIT_INFO};
            CHECK(xrWaitFrame(session,&wi,&fs));
            XrFrameBeginInfo bi{XR_TYPE_FRAME_BEGIN_INFO};
            CHECK(xrBeginFrame(session,&bi));
            XrFrameEndInfo end{XR_TYPE_FRAME_END_INFO};
            end.environmentBlendMode=blend;
            end.displayTime=fs.predictedDisplayTime;
            XrCompositionLayerProjectionView projections[2][2]{};
            XrCompositionLayerProjection layers[2]{
                {XR_TYPE_COMPOSITION_LAYER_PROJECTION,nullptr,0,XR_NULL_HANDLE,2,projections[0]},
                {XR_TYPE_COMPOSITION_LAYER_PROJECTION,nullptr,XR_COMPOSITION_LAYER_BLEND_TEXTURE_SOURCE_ALPHA_BIT,
                 XR_NULL_HANDLE,2,projections[1]}
            };
            const XrCompositionLayerBaseHeader* headers[]{
                reinterpret_cast<const XrCompositionLayerBaseHeader*>(&layers[0]),
                reinterpret_cast<const XrCompositionLayerBaseHeader*>(&layers[1])
            };
            try {
                if (focused && !opticsSent) {
                    // VIEW produces the eye-to-head pose without the world-space transform.
                    XrView eyes[2]{{XR_TYPE_VIEW},{XR_TYPE_VIEW}};
                    if (locate(head,fs.predictedDisplayTime,eyes)) {
                        selectFloor(fs.predictedDisplayTime);
                        bridge.publishOptics(eyes);
                        opticsSent=true;
                    }
                }
                layers[0].space=layers[1].space=world;
                if (opticsSent) pose(predictionMs,fs.predictedDisplayTime);
                const bool hasSource=videoCount>0 || pending;
                if (fs.shouldRender && hasSource) renderer.acquire();
                const auto cutoff=fs.shouldRender && focused && !pending ?
                    displayNs(fs.predictedDisplayTime)-fs.predictedDisplayPeriod*3/2 : 0;
                int64_t pickedAt=0;
                const auto pick=renderer.pick(bridge,pickedAt,cutoff);
                if (pick==Renderer::Pick::Ready || pick==Renderer::Pick::RetryReady) pending=true;
                if (fs.shouldRender && (hasSource || pending)) {
                    if (!hasSource) renderer.acquire();
                    XrView views[2]{{XR_TYPE_VIEW},{XR_TYPE_VIEW}};
                    if (locate(world,fs.predictedDisplayTime,views)) {
                        end.layerCount=renderer.draw(views,projections);
                        end.layers=headers;
                    }
                    renderer.release();
                }
            } catch (...) {
                try { renderer.release(); } catch (...) { WARN("XR swapchain release failed"); }
                end.layerCount=0;
                xrEndFrame(session,&end);
                throw;
            }
            auto result=xrEndFrame(session,&end);
            if (end.layerCount==2 && (result==XR_ERROR_LAYER_LIMIT_EXCEEDED ||
                result==XR_ERROR_LAYER_INVALID || result==XR_ERROR_VALIDATION_FAILURE)) {
                WARN("XR rejected dual projection result=%d, switching to wide only",int(result));
                renderer.disableDetail();
                continue;
            }
            checkResult(result,"xrEndFrame");
            const int64_t submitted=nowNs();
            if (end.layerCount) {
                if (end.layerCount==2) ++dualCount;
                if (++videoCount==1) {
                    bridge.env->CallVoidMethod(bridge.activity,bridge.first);
                    bridge.check();
                }
                freshCount+=pending;
                pending=false;
            }
            if (!last || submitted-last>=2000000000) {
                INFO("XR submitted=%d fresh=%d reuse=%d periodNs=%lld gazeValid=%d gazeTimed=%d dual=%d",
                    videoCount,freshCount,videoCount-freshCount,(long long)fs.predictedDisplayPeriod,gazeSamples,gazeTimed,dualCount);
                last=submitted;
            }
        }
        INFO("XR exit video=%d fresh=%d",videoCount,freshCount);
    }
};
}

extern "C" JNIEXPORT void JNICALL
Java_dev_svr2k_psvrp_headset_StreamActivity_render(JNIEnv* env,jobject activity,jint predictionMs,jboolean probe,
        jboolean gaze,jint width,jint height,jint renderWidth,jint renderHeight,jint inner,jint outer) {
    try {
        Client client(env,activity);
        const VideoLayout video{width,height,renderWidth,renderHeight,inner*.001f,outer*.001f};
        client.init(probe,gaze,video);
        client.loop(predictionMs);
    } catch (const std::exception& e) {
        WARN("XR failed: %s",e.what());
        if (!env->ExceptionCheck()) env->ThrowNew(env->FindClass("java/lang/IllegalStateException"),e.what());
    }
}
