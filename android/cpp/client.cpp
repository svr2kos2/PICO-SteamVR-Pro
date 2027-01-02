#include "renderer.hpp"
#include "gaze.hpp"
#include "face.hpp"
#include "hands.hpp"
#include "passthrough.hpp"
#include "passthrough_hud.hpp"
#include "arm_layer.hpp"
#include "arm_runtime.hpp"
#include "spatial_anchor.hpp"
#include "floor.hpp"
#include "floor_plane.hpp"
#include <android/native_window_jni.h>
#include <cmath>
#include <cstdio>
#include <sys/system_properties.h>
#include <unistd.h>

namespace {
struct Bridge final : Receiver {
    JNIEnv* env;
    jobject activity;
    jmethodID openStereo,resize,mix,stop,fetch,input,optics,closed,decoding,future,queued,first,eyePermission,handPermission,xrFocus;
    jmethodID xrTiming,passthroughShown,supportArms,faceEpoch,faceStatus,floorUpdate,floorPlanesAllowed,streamForeground;
    jfloatArray meta,sample,joints,expressions;
    static constexpr int metaCount=sizeof(Meta)/sizeof(float);

    Bridge(JNIEnv* e,jobject a):env(e),activity(a) {
        auto c=env->GetObjectClass(a);
        auto method=[&](const char* name,const char* signature) {
            auto id=env->GetMethodID(c,name,signature);
            require(id!=nullptr,name);
            return id;
        };
        openStereo=method("onStereoSurfaces","(Landroid/view/Surface;Landroid/view/Surface;)V");
        resize=method("nextVideo","()[I");
        mix=method("nextMix","()[F");
        stop=method("closeDecoder","()V");
        fetch=method("latch","(J[F)[B");
        input=method("tracking","(JJ[FII[FII[F)Z");
        optics=method("optics","([FZZ)V");
        closed=method("stopping","()Z");
        decoding=method("decoding90Hz","()Z");
        future=method("futureFrame","()Z");
        queued=method("pendingImages","()I");
        first=method("firstFrame","()V");
        xrTiming=method("xrTiming","(JJJJI)V");
        eyePermission=method("eyePermission","()Z");
        handPermission=method("handPermission","()Z");
        faceEpoch=method("faceEpoch","()I");
        faceStatus=method("faceStatus","()I");
        xrFocus=method("xrFocus","(ZZ)V");
        streamForeground=method("streamForeground","()Z");
        floorUpdate=method("floorUpdate","(IIF)V");
        floorPlanesAllowed=method("floorPlanesAllowed","()Z");
        supportArms=method("supportArmPassthrough","()Z");
        passthroughShown=method("passthroughShown","(ZZZZ)V");
        meta=env->NewFloatArray(metaCount);
        sample=env->NewFloatArray(11);
        joints=env->NewFloatArray(2*HandSample::stride);
        expressions=env->NewFloatArray(2+XR_FACE_EXPRESSION_COUNT_BD);
        check();
    }

    void check() { require(!env->ExceptionCheck(),"Android callback failed"); }
    bool decoding90Hz() override {
        bool active=env->CallBooleanMethod(activity,decoding);
        check();
        return active;
    }
    bool futureFrame() override {
        bool active=env->CallBooleanMethod(activity,future);
        check();
        return active;
    }
    int pendingImages() override {
        int count=env->CallIntMethod(activity,queued);
        check();
        return count;
    }
    bool stopping() {
        bool value=env->CallBooleanMethod(activity,closed);
        check();
        return value;
    }
    bool nextMix(VideoMix& current) {
        auto pair=static_cast<jfloatArray>(env->CallObjectMethod(activity,mix));
        check();
        if (!pair) return false;
        require(env->GetArrayLength(pair)==4,"Invalid presentation controls");
        float n[4];
        env->GetFloatArrayRegion(pair,0,4,n);
        env->DeleteLocalRef(pair);
        check();
        current={n[0],n[1],n[2]!=0,n[3]!=0,current.extended};
        return true;
    }
    bool nextVideo(VideoLayout& video) {
        auto dims=static_cast<jintArray>(env->CallObjectMethod(activity,resize));
        check();
        if (!dims) return false;
        require(env->GetArrayLength(dims)==4,"Invalid VID4 resize request");
        jint n[4];
        env->GetIntArrayRegion(dims,0,4,n);
        env->DeleteLocalRef(dims);
        check();
        const auto profile=aadt_profile::profile(n[2]);
        require(profile.validCanvas(n[0],n[1]) || profile.planarCanvas(n[0],n[1]),"Unknown VID4 resize profile");
        video={n[0],n[1],n[2],n[2],1.f,profile.outer*.001f,n[3]!=0};
        return true;
    }
    void start(ANativeWindow* window,ANativeWindow* right) override {
        jobject surface=ANativeWindow_toSurface(env,window);
        require(surface!=nullptr,"Cannot create decoder Surface");
        jobject second=ANativeWindow_toSurface(env,right);
        require(second!=nullptr,"Cannot create right decoder Surface");
        env->CallVoidMethod(activity,openStereo,surface,second);
        env->DeleteLocalRef(second);
        env->DeleteLocalRef(surface);
        check();
    }
    bool latch(int64_t pts,Meta& dest,std::span<uint8_t> mask) override {
        auto bytes=static_cast<jbyteArray>(env->CallObjectMethod(activity,fetch,jlong(pts),meta));
        check();
        float values[metaCount];
        env->GetFloatArrayRegion(meta,0,metaCount,values);
        check();
        memcpy(&dest,values,sizeof(dest));
        if (!bytes) return false;
        require(mask.size()==maskBytes && env->GetArrayLength(bytes)==maskBytes,"Unexpected AADT mask size");
        env->GetByteArrayRegion(bytes,0,maskBytes,reinterpret_cast<jbyte*>(mask.data()));
        env->DeleteLocalRef(bytes);
        check();
        return true;
    }
    bool eyeAllowed() {
        bool allowed=env->CallBooleanMethod(activity,eyePermission);
        check();
        return allowed;
    }
    bool handsAllowed() {
        bool allowed=env->CallBooleanMethod(activity,handPermission);
        check();
        return allowed;
    }
    bool foreground() {
        bool value=env->CallBooleanMethod(activity,streamForeground);
        check();
        return value;
    }
    bool publish(int64_t time,const XrPosef& pose,int64_t sensorNs,XrQuaternionf gaze,
                 const HandSample* hands,const FaceSample& face) {
        const auto p=pose.position;
        const auto q=pose.orientation;
        float norm=q.x*q.x+q.y*q.y+q.z*q.z+q.w*q.w;
        if (!(norm>=.98f && norm<=1.02f && std::abs(p.x)<10000.f &&
              std::abs(p.y)<10000.f && std::abs(p.z)<10000.f)) return false;
        const float k=1.f/std::sqrt(norm);
        float values[]={p.x,p.y,p.z,q.x*k,q.y*k,q.z*k,q.w*k,gaze.x,gaze.y,gaze.z,gaze.w};
        env->SetFloatArrayRegion(sample,0,11,values);
        check();
        if (hands && (hands->mask[0] || hands->mask[1])) {
            env->SetFloatArrayRegion(joints,0,hands->data.size(),hands->data.data());
            check();
        }
        if (face.flags&7) {
            env->SetFloatArrayRegion(expressions,0,face.values.size(),face.values.data());
            check();
        }
        bool validEye=env->CallBooleanMethod(activity,input,jlong(time),jlong(sensorNs),sample,
            hands?hands->mask[0]:0,hands?hands->mask[1]:0,hands?joints:nullptr,
            face.epoch,face.flags,(face.flags&7)?expressions:nullptr);
        check();
        return validEye;
    }
    void publishOptics(const XrView (&views)[2],bool peripheralVrs,bool handsReady) {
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
        env->CallVoidMethod(activity,optics,data,jboolean(peripheralVrs),jboolean(handsReady));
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
    XrSystemId system{};
    XrSession session{};
    XrSpace world{},head{};
    Renderer renderer;
    Gaze gaze;
    FaceTracker face;
    bool faceNegotiated=false;
    Hands hands;
    SpatialAnchors anchors;
    Floor floor;
    FloorPlanes floorPlanes;
    bool planeSupport=false,planeAccess=false,checkingPlanes=false;
    XrTime nextPlanePermission{};
    Passthrough passthrough;
    PassthroughHud hud;
    ArmLayer arms;
    size_t armGate=0;
    bool armFailed=false, allowClearMask=true;
    bool samplingEyes=false;
    int64_t retryArmStop=0;
    VideoMix mix;
    bool controls=false,alphaBlend=false;
    XrEnvironmentBlendMode passthroughBlend{};
    int handSamples[2]{};
    int gazeSamples=0,gazeTimed=0;
    PFN_xrConvertTimespecTimeToTimeKHR xrTime{};
    PFN_xrConvertTimeToTimespecTimeKHR monotonic{};
    XrEnvironmentBlendMode blend=XR_ENVIRONMENT_BLEND_MODE_OPAQUE;
    bool running=false,focused=false,refresh=false,localFloor=false,handsReady=false;
    bool visible=false,retryPassthroughOnFocus=false;
    Client(JNIEnv* env,jobject activity):bridge(env,activity) {}
    ~Client() {
        face.stop();
        arms.disable();
        floorPlanes.close();
        anchors.close();
        floor.close();
        hud.close();
        passthrough.close();
        bridge.close();
        hands.close();
        gaze.close();
        if (head) xrDestroySpace(head);
        if (world) xrDestroySpace(world);
        renderer.close(session);
        if (xr) xrDestroyInstance(xr);
    }
    void updatePassthrough(bool presenting) {
        const auto previous=mix;
        const bool adjusted=bridge.nextMix(mix) && previous.brightness==mix.brightness;
        if (previous.arms!=mix.arms || previous.protectOverlay!=mix.protectOverlay ||
            (previous.passthrough>0)!=(mix.passthrough>0))
            INFO("XR mix arms=%d protectOverlay=%d room=%.3f",mix.arms,mix.protectOverlay,mix.passthrough);
        const bool prior=passthrough.active();
        const bool request=focused && mix.arms && !armFailed;
        if (request && !arms.available()) {
            try {
                require(armGate!=0,"No verified arm extension");
                auto status=proc<ArmLayer::Status>(xr,"xrSetArmSegmentStatusPICO");
                auto notify=proc<ArmLayer::Notify>(xr,"xrArmSegNotifyAlgEventPICO");
                arm_runtime::checkSession(session,armGate);
                arms.bind(session,status,notify);
            } catch (const std::exception& error) {
                WARN("XR arm composition unavailable: %s",error.what());
                armFailed=true;
            }
        }
        if (request) retryArmStop=0;
        else if (!retryArmStop || nowNs()>=retryArmStop) {
            const bool stopping=arms.active() || retryArmStop!=0;
            const auto result=arms.stop();
            if (stopping && !retryArmStop) INFO("XR arm stop result=%d",int(result));
            retryArmStop=XR_FAILED(result)?nowNs()+1'000'000'000:0;
        }
        const bool room=presenting && mix.passthrough>0;
        const auto result=passthrough.update(xr,session,world,room || (request && arms.available()));
        if (XR_FAILED(result)) {
            retryPassthroughOnFocus=!focused;
            WARN("XR passthrough unavailable result=%d, continuing video",int(result));
        }
        if (request && !armFailed) {
            arms.tick(passthrough.active(),nowNs());
            if (!arms.active()) {
                WARN("XR arm composition failed, keeping background control independent");
                armFailed=true;
                arms.disable();
                if (!room) passthrough.update(xr,session,world,false);
            }
        }
        if (passthrough.active()!=prior) INFO("XR passthrough active=%d",passthrough.active());
        hud.notice.update(mix,passthrough.active(),arms.active(),focused,nowNs(),adjusted);
    }
    void attachInputs() {
        // OpenXR permits one successful attachment per session. A rejected
        // optional hand profile must not take the working gaze binding down.
        auto attach=[&]() {
            XrActionSet sets[2]{};
            uint32_t n=0;
            if (gaze.actionSet()) sets[n++]=gaze.actionSet();
            if (hands.actionSet()) sets[n++]=hands.actionSet();
            XrSessionActionSetsAttachInfo info{XR_TYPE_SESSION_ACTION_SETS_ATTACH_INFO,nullptr,n,sets};
            return !n || XR_SUCCEEDED(xrAttachSessionActionSets(session,&info));
        };
        bool attached=attach();
        if (!attached && hands.actionSet()) {
            WARN("XR pinch binding unavailable, using fingertip distance");
            hands.dropActions();
            attached=attach();
        }
        if (!attached) {
            WARN("XR gaze binding unavailable, using centered focus");
            gaze.close();
        } else if (gaze.actionSet()) gaze.createSpace(session);
    }
    void init(bool probe,bool allowGaze,bool allowHands,const VideoLayout& video,bool allowControls,bool allowFace) {
        controls=allowControls;
        faceNegotiated=allowFace && !probe;
        JavaVM* vm=nullptr;
        bridge.env->GetJavaVM(&vm);
        XrLoaderInitInfoAndroidKHR loader{XR_TYPE_LOADER_INIT_INFO_ANDROID_KHR,nullptr,vm,bridge.activity};
        CHECK(XR_PROC(XR_NULL_HANDLE,xrInitializeLoaderKHR)(
            reinterpret_cast<const XrLoaderInitInfoBaseHeaderKHR*>(&loader)));
        uint32_t n=0;
        CHECK(xrEnumerateInstanceExtensionProperties(nullptr,0,&n,nullptr));
        mix.extended=controls && bridge.env->CallBooleanMethod(bridge.activity,bridge.supportArms);
        bridge.check();
        if (mix.extended) {
            // Lab's verified XRRuntime profiles. Extension selection must
            // precede xrCreateInstance, but activation waits for the dial.
            try {
                armGate=arm_runtime::prepare();
                CHECK(xrEnumerateInstanceExtensionProperties(nullptr,0,&n,nullptr));
            } catch (const std::exception& error) {
                WARN("XR arm extension unavailable: %s",error.what());
                armGate=0;
            }
        }
        std::vector<XrExtensionProperties> list(n,{XR_TYPE_EXTENSION_PROPERTIES});
        CHECK(xrEnumerateInstanceExtensionProperties(nullptr,n,&n,list.data()));
        std::vector<const char*> extensions{
            XR_KHR_ANDROID_CREATE_INSTANCE_EXTENSION_NAME,XR_KHR_VULKAN_ENABLE2_EXTENSION_NAME,
            XR_KHR_CONVERT_TIMESPEC_TIME_EXTENSION_NAME
        };
        bool gazeExtension=false,handExtension=false,interaction=false,passExtension=false;
        for (const auto& ext:list) {
            if (strstr(ext.extensionName,"color") || strstr(ext.extensionName,"hdr") ||
                strstr(ext.extensionName,"HDR") || strstr(ext.extensionName,"gamut"))
                INFO("XR color extension %s",ext.extensionName);
            if (controls && !strcmp(ext.extensionName,XR_FB_PASSTHROUGH_EXTENSION_NAME))
                passExtension=true;
            if (controls && !strcmp(ext.extensionName,XR_FB_COMPOSITION_LAYER_ALPHA_BLEND_EXTENSION_NAME))
                alphaBlend=true;
            if (allowGaze && !strcmp(ext.extensionName,XR_EXT_EYE_GAZE_INTERACTION_EXTENSION_NAME))
                gazeExtension=true;
            if (allowHands && !strcmp(ext.extensionName,XR_EXT_HAND_TRACKING_EXTENSION_NAME))
                handExtension=true;
            if (allowHands && !strcmp(ext.extensionName,XR_EXT_HAND_INTERACTION_EXTENSION_NAME))
                interaction=true;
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
        if (handExtension) extensions.push_back(XR_EXT_HAND_TRACKING_EXTENSION_NAME);
        if (handExtension && interaction) extensions.push_back(XR_EXT_HAND_INTERACTION_EXTENSION_NAME);
        if (passExtension) extensions.push_back(XR_FB_PASSTHROUGH_EXTENSION_NAME);
        if (passExtension && alphaBlend) extensions.push_back(XR_FB_COMPOSITION_LAYER_ALPHA_BLEND_EXTENSION_NAME);
        const auto baseExtensions=extensions.size();
        bool anchorSupport=anchors.configure(bridge.env,bridge.activity,list,extensions);
        const auto withoutArms=extensions.size();
        auto listed=[&](const char* name) {
            for (const auto& ext:list) if (!strcmp(ext.extensionName,name)) return true;
            return false;
        };
        constexpr auto armName="XR_PICO_arm_seethrough_effect";
        constexpr auto maskName="XR_BD_composition_layer_vst_mask";
        if (armGate && passExtension && listed(armName) && listed(maskName)) {
            extensions.push_back(armName);
            extensions.push_back(maskName);
        } else armGate=0;
        bool faceExtension=faceNegotiated && listed(XR_BD_FACIAL_SIMULATION_EXTENSION_NAME);
        if (faceExtension) extensions.push_back(XR_BD_FACIAL_SIMULATION_EXTENSION_NAME);
        const auto withoutPlanes=extensions.size();
        planeSupport=floorPlanes.configure(list,extensions);
        bool hudSupport=passExtension && !probe && listed(XR_KHR_ANDROID_SURFACE_SWAPCHAIN_EXTENSION_NAME);
        if (hudSupport) extensions.push_back(XR_KHR_ANDROID_SURFACE_SWAPCHAIN_EXTENSION_NAME);
        XrInstanceCreateInfoAndroidKHR android{XR_TYPE_INSTANCE_CREATE_INFO_ANDROID_KHR,nullptr,vm,bridge.activity};
        XrInstanceCreateInfo ci{XR_TYPE_INSTANCE_CREATE_INFO,&android};
        strcpy(ci.applicationInfo.applicationName,"PICO SteamVR Pro");
        ci.applicationInfo.apiVersion=XR_MAKE_VERSION(1,0,34);
        ci.enabledExtensionCount=extensions.size();
        ci.enabledExtensionNames=extensions.data();
        auto create=[&]() {
            XrResult value{};
            for (int attempt=0;attempt<3;++attempt) {
                xr=XR_NULL_HANDLE;
                value=xrCreateInstance(&ci,&xr);
                if (value!=XR_ERROR_EXTENSION_NOT_PRESENT) break;
            }
            return value;
        };
        // PICO's first pass can return EXTENSION_NOT_PRESENT even for
        // enumerated extensions. Retry the complete list before dropping BD.
        XrResult result=create();
        if (hudSupport && XR_FAILED(result)) {
            WARN("XR rejected HUD extension result=%d, retrying without it",int(result));
            hudSupport=false;
            --ci.enabledExtensionCount;
            result=create();
        }
        if (planeSupport && XR_FAILED(result)) {
            WARN("XR rejected floor planes result=%d, keeping other extensions",result);
            planeSupport=false;
            ci.enabledExtensionCount=withoutPlanes;
            result=create();
        }
        if (faceExtension && XR_FAILED(result)) {
            WARN("XR rejected face extension result=%d, preserving other extensions",result);
            faceExtension=false;
            --ci.enabledExtensionCount;
            result=create();
        }
        if (armGate && XR_FAILED(result)) {
            WARN("XR rejected arms result=%d, retrying with normal video and anchors",result);
            armGate=0;
            ci.enabledExtensionCount=withoutArms;
            result=create();
        }
        if (anchorSupport && XR_FAILED(result)) {
            WARN("XR rejected anchors result=%d, continuing without spatial data",result);
            anchorSupport=false;
            ci.enabledExtensionCount=baseExtensions;
            xr=XR_NULL_HANDLE;
            result=xrCreateInstance(&ci,&xr);
        }
        auto retry=[&](bool& enabled,const char* name) {
            if (XR_SUCCEEDED(result) || !enabled) return;
            WARN("XR rejected extension list result=%d, retrying without %s",result,name);
            enabled=false;
            --ci.enabledExtensionCount;
            xr=XR_NULL_HANDLE;
            result=xrCreateInstance(&ci,&xr);
        };
        if (passExtension) retry(alphaBlend,"explicit alpha blend");
        retry(passExtension,"passthrough");
        if (handExtension) retry(interaction,"pinch");
        retry(handExtension,"hands");
        retry(gazeExtension,"gaze");
        CHECK(result);
        xrTime=XR_PROC(xr,xrConvertTimespecTimeToTimeKHR);
        monotonic=XR_PROC(xr,xrConvertTimeToTimespecTimeKHR);
        XrSystemGetInfo sys{XR_TYPE_SYSTEM_GET_INFO,nullptr,XR_FORM_FACTOR_HEAD_MOUNTED_DISPLAY};
        CHECK(xrGetSystem(xr,&sys,&system));
        if (faceExtension) {
            XrSystemFacialSimulationPropertiesBD support{XR_TYPE_SYSTEM_FACIAL_SIMULATION_PROPERTIES_BD};
            XrSystemProperties properties{XR_TYPE_SYSTEM_PROPERTIES,&support};
            if (xrGetSystemProperties(xr,system,&properties)==XR_SUCCESS && support.supportsFaceTracking) {
                try {
                    face.bind(XR_PROC(xr,xrCreateFaceTrackerBD),XR_PROC(xr,xrDestroyFaceTrackerBD),
                              XR_PROC(xr,xrGetFacialSimulationDataBD));
                } catch (const std::exception& error) {
                    WARN("XR face tracking unavailable: %s",error.what());
                }
            }
        }
        CHECK(xrEnumerateEnvironmentBlendModes(xr,system,stereo,0,&n,nullptr));
        require(n>0,"No XR blend mode");
        std::vector<XrEnvironmentBlendMode> modes(n);
        CHECK(xrEnumerateEnvironmentBlendModes(xr,system,stereo,n,&n,modes.data()));
        blend=modes.front();
        for (auto m:modes) if (m==XR_ENVIRONMENT_BLEND_MODE_OPAQUE) blend=m;
        passthroughBlend=blend;
        for (auto m:modes) if (m==XR_ENVIRONMENT_BLEND_MODE_ALPHA_BLEND) passthroughBlend=m;
        passthrough.allow(passExtension);
        if (controls) INFO("XR CTL1 passthrough=%d blend=%d explicitAlpha=%d",passExtension,passthroughBlend,alphaBlend);
        auto binding=renderer.init(xr,system);
        XrSessionCreateInfo si{XR_TYPE_SESSION_CREATE_INFO,&binding};
        si.systemId=system;
        CHECK(xrCreateSession(xr,&si,&session));
        anchors.init(xr,session,anchorSupport);
        floorPlanes.init(xr,system,session,planeSupport);
        XrReferenceSpaceCreateInfo space{XR_TYPE_REFERENCE_SPACE_CREATE_INFO,nullptr,XR_REFERENCE_SPACE_TYPE_LOCAL,identity};
        CHECK(xrCreateReferenceSpace(session,&space,&world));
        floor.init(session,localFloor);
        space.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_VIEW;
        CHECK(xrCreateReferenceSpace(session,&space,&head));
        if (hudSupport) {
            try { hud.init(xr,session,head,bridge.env,bridge.activity); }
            catch (const std::exception& error) {
                WARN("XR passthrough HUD unavailable: %s",error.what());
                if (bridge.env->ExceptionCheck()) bridge.env->ExceptionClear();
                hud.close();
            }
        }
        floor.observe(head,[](const Floor::Diagnostic& d) {
            INFO("XR floor diagnostic time=%lld generation=%d source=%d initialY=%.4f shiftY=%.4f "
                 "base=LOCAL localFloorValid=%d localFloorY=%.4f localFloorFlags=0x%llx "
                 "stageValid=%d stageY=%.4f stageFlags=0x%llx "
                 "headValid=%d headY=%.4f headFlags=0x%llx headAboveLocalFloor=%.4f headAboveStage=%.4f",
                 static_cast<long long>(d.time),d.generation,d.source,d.initialY,d.shift,
                 d.localFloor.valid(),d.localFloor.y,static_cast<unsigned long long>(d.localFloor.flags),
                 d.stage.valid(),d.stage.y,static_cast<unsigned long long>(d.stage.flags),
                 d.head.valid(),d.head.y,static_cast<unsigned long long>(d.head.flags),
                 d.head.y-d.localFloor.y,d.head.y-d.stage.y);
        });
        if (gazeExtension && bridge.eyeAllowed()) gaze.init(xr,system);
        if (handExtension && bridge.handsAllowed()) hands.init(xr,system,session,interaction);
        attachInputs();
        renderer.setup(xr,system,session,bridge,video,3000,probe);
        INFO("XR ready LOCAL stereo %dx%d blend=%d gaze=%d hands=%d",video.width,video.height,blend,gaze.active(),hands.active());
    }
    void stopFloorCheck() {
        floor.pausePlanes();
        if (checkingPlanes) floorPlanes.tick(world,0,false);
        checkingPlanes=false;
        nextPlanePermission=0;
    }
    void checkFloor(XrTime t) {
        if (!planeSupport) return;
        if (t>=nextPlanePermission) {
            const bool allowed=bridge.env->CallBooleanMethod(bridge.activity,bridge.floorPlanesAllowed);
            bridge.check();
            if (planeAccess && !allowed) {
                stopFloorCheck();
                floor.discardPlanes();
            }
            planeAccess=allowed;
            nextPlanePermission=t+(allowed && floor.wantsPlanes(t)?100000000LL:1000000000LL);
        }
        if (!planeAccess) return;
        if (!floor.wantsPlanes(t)) {
            if (checkingPlanes) stopFloorCheck();
            return;
        }
        if (!checkingPlanes) {
            checkingPlanes=true;
            INFO("XR floor plane check started");
        }
        floor.beginPlanes(t);
        if (auto planes=floorPlanes.tick(floor.planeSpace(world),t,true)) {
            if (auto result=floor.planes(*planes,t)) {
                INFO("XR floor plane verified localY=%.4f worldY=%.4f referenceY=%.4f difference=%.4f effectiveY=%.4f",
                     result->local,result->plane,result->reference,result->plane-result->reference,result->effective);
            } else if (!planes->empty()) {
                const auto& p=planes->front();
                INFO("XR floor plane check candidates=%zu firstLocalY=%.4f extent=%.2fx%.2f",
                     planes->size(),p.y,p.width,p.height);
            } else INFO("XR floor plane check candidates=0");
        }
    }
    void reportFloor() {
        const auto& s=floor.current;
        INFO("XR floor generation=%d source=%d shiftY=%.4f",s.generation,s.source,s.shift);
        bridge.env->CallVoidMethod(bridge.activity,bridge.floorUpdate,jint(s.generation),jint(s.source),jfloat(s.shift));
        bridge.check();
    }
    bool events(bool projected) {
        for (;;) {
            XrEventDataBuffer event{XR_TYPE_EVENT_DATA_BUFFER};
            auto r=xrPollEvent(xr,&event);
            if (r==XR_EVENT_UNAVAILABLE) return true;
            CHECK(r);
            if (event.type==XR_TYPE_EVENT_DATA_INSTANCE_LOSS_PENDING) return false;
            if (event.type==XR_TYPE_EVENT_DATA_REFERENCE_SPACE_CHANGE_PENDING) {
                const auto& change=*reinterpret_cast<const XrEventDataReferenceSpaceChangePending*>(&event);
                if (change.referenceSpaceType==XR_REFERENCE_SPACE_TYPE_LOCAL) {
                    hud.rebaseAt=change.changeTime;
                    stopFloorCheck();
                }
                if (floor.changed(change)) reportFloor();
                anchors.invalidate(&change);
                continue;
            }
            if (event.type!=XR_TYPE_EVENT_DATA_SESSION_STATE_CHANGED) continue;
            auto state=reinterpret_cast<XrEventDataSessionStateChanged*>(&event)->state;
            INFO("XR state=%d",state);
            if (focused && state!=XR_SESSION_STATE_FOCUSED) {
                hud.follow.reset();
                anchors.invalidate();
                stopFloorCheck();
            }
            if (focused!=(state==XR_SESSION_STATE_FOCUSED)) floor.refresh();
            focused=state==XR_SESSION_STATE_FOCUSED;
            visible=focused || state==XR_SESSION_STATE_VISIBLE;
            // A rejection during a system overlay must not disable the rest of the session.
            if (focused && retryPassthroughOnFocus) {
                passthrough.allow(true);
                retryPassthroughOnFocus=false;
            }
            if (!focused) face.stop();
            bridge.env->CallVoidMethod(bridge.activity,bridge.xrFocus,jboolean(focused),jboolean(visible));
            bridge.check();
            if (state==XR_SESSION_STATE_READY && !running) {
                XrSessionBeginInfo begin{XR_TYPE_SESSION_BEGIN_INFO,nullptr,stereo};
                CHECK(xrBeginSession(session,&begin));
                running=true;
            } else if (state==XR_SESSION_STATE_STOPPING && running) {
                arms.stop();
                passthrough.close();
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
    void pose(int predictionMs,XrTime display,bool presenting) {
        timespec now{};
        clock_gettime(CLOCK_MONOTONIC,&now);
        XrTime time{};
        CHECK(xrTime(xr,&now,&time));
        FaceSample expression{};
        if (faceNegotiated) {
            const int epoch=bridge.env->CallIntMethod(bridge.activity,bridge.faceEpoch);
            bridge.check();
            int blocked=FaceSample::paused;
            if (focused && (epoch&1)) {
                blocked=bridge.env->CallIntMethod(bridge.activity,bridge.faceStatus);
                bridge.check();
            }
            // Process a stop even when xrLocateSpace(head) is temporarily invalid.
            expression=face.sample(session,display,epoch,blocked);
        }
        XrSpaceLocation sample{XR_TYPE_SPACE_LOCATION};
        auto get=[&](XrTime t) {
            return xrLocateSpace(head,world,t,&sample)==XR_SUCCESS && valid(sample.locationFlags);
        };
        samplingEyes=focused && gaze.active() && bridge.eyeAllowed();
        if (get(time+predictionMs*1000000LL) || (predictionMs && get(time))) {
            const bool eyes=samplingEyes;
            const bool trackHands=presenting && handsReady && bridge.handsAllowed();
            XrActiveActionSet sets[2]{};
            XrActionsSyncInfo sync{XR_TYPE_ACTIONS_SYNC_INFO,nullptr,0,sets};
            if (eyes) sets[sync.countActiveActionSets++]={gaze.actionSet(),XR_NULL_PATH};
            if (focused && trackHands && hands.actionSet()) sets[sync.countActiveActionSets++]={hands.actionSet(),XR_NULL_PATH};
            const auto result=sync.countActiveActionSets?xrSyncActions(session,&sync):XR_SUCCESS;
            bool synced=result==XR_SUCCESS;
            if (XR_FAILED(result) && sync.countActiveActionSets==2) {
                sync.countActiveActionSets=1;
                synced=xrSyncActions(session,&sync)==XR_SUCCESS;
            }
            Gaze::Sample eye{};
            if (eyes && synced) eye=gaze.sample(session,world,display,time);
            if (!eyes && (expression.flags&1)) expression.removeGaze();
            if (eyes && synced && (expression.epoch&1) && !(expression.flags&~3)) {
                // Do not subtract the render-predicted POS1 from a display-time eye pose.
                const auto local=gaze.sample(session,head,display,time,true);
                expression.gaze(local.direction,local.measured,time);
            }
            // Locate unpredicted joints at the monotonic POS1 sample time in
            // the same floor-adjusted space. VISIBLE permits a joint query without actions.
            HandSample sampleHands;
            if (trackHands && result!=XR_SESSION_LOSS_PENDING) {
                sampleHands=hands.sample(session,world,time,focused && result!=XR_SESSION_NOT_FOCUSED,result==XR_SUCCESS);
                for (int i=0;i<2;++i) if (sampleHands.mask[i]) ++handSamples[i];
            }
            const auto measured=sensorNs(eye.measured);
            if (measured) ++gazeTimed;
            if (bridge.publish(now.tv_sec*1000000000LL+now.tv_nsec,sample.pose,measured,eye.direction,
                               handsReady?&sampleHands:nullptr,expression))
                ++gazeSamples;
        }
    }
    int64_t displayNs(XrTime t) {
        timespec ts{};
        CHECK(monotonic(xr,t,&ts));
        return ts.tv_sec*1000000000LL+ts.tv_nsec;
    }
    void loop(int predictionMs,FILE* trace,pacing::Trial trial,pacing::Mode normal,bool probe) {
        int64_t last=0;
        int64_t firstVideo=0;
        int previousBlock=-1;
        unsigned rows=0;
        const bool layersTest=pacing::layerTrial(trial);
#ifdef PSVRP_DEBUG_READBACK
        if (layersTest) renderer.enableLayerTrial();
#endif
        INFO("XR pacing default=stereo windowUs=%d",
             normal==pacing::Mode::Balanced?int(pacing::standardWindowNs/1000):0);
        if (trace) {
            std::fputs("block,begin,display,start,deadline,initialEmpty,retried,carried,queued,next,acquired,fence,pts,picked,drawn,submitted,layers,fresh,focused",trace);
            if (layersTest) std::fputs(",waitStart,waitEnd,profile,gpuTag,gpuNs,shouldRender",trace);
            std::fputc('\n',trace);
            INFO("XR timing armed %s",layersTest || trial==pacing::Trial::Threshold?"warmup 12s, twelve 10s blocks":
                 trial==pacing::Trial::Pairs?"warmup 10s, eight 7s blocks":"warmup 12s, six 16s blocks");
        }
        int freshCount=0,videoCount=0,dualCount=0;
        bool pending=false,opticsSent=false,displayed=false;
        int previousPassthrough=-1;
        while (!bridge.stopping() && events(videoCount>0)) {
            if (!running) { usleep(5000); continue; }
            const bool presenting=focused || (visible && bridge.foreground());
            if (controls && opticsSent) updatePassthrough(presenting);
            VideoLayout replacement{};
            if (bridge.nextVideo(replacement)) {
                renderer.setup(xr,system,session,bridge,replacement,3000,probe);
                pending=displayed=false;
#ifdef PSVRP_DEBUG_READBACK
                if (layersTest && trace) renderer.enableLayerTrial();
#endif
            }
            XrFrameState fs{XR_TYPE_FRAME_STATE};
            XrFrameWaitInfo wi{XR_TYPE_FRAME_WAIT_INFO};
            const int64_t waitStart=layersTest && trace?nowNs():0;
            CHECK(xrWaitFrame(session,&wi,&fs));
            const int64_t waitEnd=nowNs();
            XrFrameBeginInfo bi{XR_TYPE_FRAME_BEGIN_INFO};
            CHECK(xrBeginFrame(session,&bi));
            const int64_t begin=trace?nowNs():0;
            const int64_t elapsed=trace && firstVideo?begin-firstVideo:0;
            const int block=pacing::trialBlock(trial,elapsed);
            const int profile=3;
            pacing::Pick sample{};
            sample.mode=pacing::trialMode(trial,block,normal);
            sample.pairWindowNs=pacing::windowNs(trial,block);
            if (block!=previousBlock) {
                INFO("XR timing block=%d mode=%d windowUs=%d profile=%d",block,int(sample.mode),int(sample.pairWindowNs/1000),profile);
                previousBlock=block;
            }
            int64_t display=0,picked=0;
            XrFrameEndInfo end{XR_TYPE_FRAME_END_INFO};
            end.environmentBlendMode=blend;
            end.displayTime=fs.predictedDisplayTime;
            XrCompositionLayerProjectionView projections[2][2]{};
            XrCompositionLayerAlphaBlendFB alpha{XR_TYPE_COMPOSITION_LAYER_ALPHA_BLEND_FB};
            alpha.srcFactorColor=alpha.srcFactorAlpha=XR_BLEND_FACTOR_ONE_FB;
            alpha.dstFactorColor=alpha.dstFactorAlpha=XR_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA_FB;
            XrCompositionLayerProjection layers[2]{
                {XR_TYPE_COMPOSITION_LAYER_PROJECTION,nullptr,
                 XrCompositionLayerFlags(XR_COMPOSITION_LAYER_BLEND_TEXTURE_SOURCE_ALPHA_BIT),
                 XR_NULL_HANDLE,2,projections[0]},
                {XR_TYPE_COMPOSITION_LAYER_PROJECTION,nullptr,XR_COMPOSITION_LAYER_BLEND_TEXTURE_SOURCE_ALPHA_BIT,
                 XR_NULL_HANDLE,2,projections[1]}
            };
            bool hudSubmitted=false;
            const XrCompositionLayerBaseHeader* headers[5]{
                passthrough.header(),
                reinterpret_cast<const XrCompositionLayerBaseHeader*>(&layers[0]),
                reinterpret_cast<const XrCompositionLayerBaseHeader*>(&layers[1])
            };
            try {
                if (focused && !opticsSent) {
                    // VIEW produces the eye-to-head pose without the world-space transform.
                    XrView eyes[2]{{XR_TYPE_VIEW},{XR_TYPE_VIEW}};
                    if (locate(head,fs.predictedDisplayTime,eyes)) {
                        if (floor.initial(session,world,fs.predictedDisplayTime)) reportFloor();
                        else WARN("XR floor unavailable, retaining LOCAL origin and retrying");
                        handsReady=hands.active() && bridge.handsAllowed();
                        bridge.publishOptics(eyes,renderer.peripheralVrsSupported(),handsReady);
                        opticsSent=true;
                    }
                }
                layers[0].space=layers[1].space=world;
                if (opticsSent) {
                    if (focused && floor.poll(world,fs.predictedDisplayTime)) reportFloor();
                    if (focused) checkFloor(fs.predictedDisplayTime);
                    anchors.tick(world,head,fs.predictedDisplayTime,focused);
                    pose(predictionMs,fs.predictedDisplayTime,presenting);
                }
                const bool hasSource=displayed || pending;
                const bool drawEnabled=fs.shouldRender && profile!=0;
                if (drawEnabled && hasSource) renderer.acquire();
                const bool eligible=fs.shouldRender && focused && !pending;
                display=displayNs(fs.predictedDisplayTime);
                const auto cutoff=eligible ? display-fs.predictedDisplayPeriod*3/2 : 0;
                const auto pick=renderer.pick(bridge,sample,cutoff);
                picked=nowNs();
                if (pick==Renderer::Pick::Ready || pick==Renderer::Pick::RetryReady) pending=true;
                // Empty frames still drain the same decoder and run the same pick
                // policy. Never count a discarded image as a fresh submission.
                if (profile==0) pending=false;
                if (drawEnabled && (hasSource || pending)) {
                    if (!hasSource) renderer.acquire();
                    XrView views[2]{{XR_TYPE_VIEW},{XR_TYPE_VIEW}};
                    if (locate(world,fs.predictedDisplayTime,views)) {
                        auto drawMix=mix;
                        if (!passthrough.active()) drawMix.passthrough=0;
                        end.layerCount=renderer.draw(views,projections,drawMix);
                        end.layers=headers+1;
                        if (passthrough.active() && end.layerCount) {
                            if (alphaBlend) layers[0].next=&alpha;
                            end.environmentBlendMode=passthroughBlend;
                            end.layers=headers;
                            ++end.layerCount;
                        }
                        if (end.layerCount && focused) {
                            if (auto* label=hud.frame(bridge.env,bridge.activity,world,fs.predictedDisplayTime)) {
                                const auto offset=end.layers==headers ? 0u : 1u;
                                headers[offset+end.layerCount++]=label;
                                hudSubmitted=true;
                            }
                        }
                        if (end.layers==headers && (arms.active() || (armGate && allowClearMask && !armFailed)))
                            headers[end.layerCount++]=arms.header(nowNs());
                    }
                    renderer.release();
                }
            } catch (...) {
                try { renderer.release(); } catch (...) { WARN("XR swapchain release failed"); }
                end.layerCount=0;
                xrEndFrame(session,&end);
                throw;
            }
            const int64_t drawn=trace?nowNs():0;
            auto result=xrEndFrame(session,&end);
            if (hudSubmitted && XR_FAILED(result) &&
                result!=XR_ERROR_SESSION_LOST && result!=XR_ERROR_INSTANCE_LOST) {
                WARN("XR rejected passthrough HUD result=%d, disabling HUD",int(result));
                hud.disabled=true;
                continue;
            }
            // Report accepted submissions, not the requested mix or merely a created layer.
            const bool shown=presenting && result==XR_SUCCESS && end.layerCount && end.layers==headers;
            const bool armShown=shown && arms.active();
            const bool sampling=focused && samplingEyes;
            const int report=int(shown) | (int(armShown)<<1) | (int(armFailed)<<2) | (int(sampling)<<3);
            if (previousPassthrough!=report) {
                INFO("XR presentation shown=%d arms=%d clearMask=%d result=%d",shown,armShown,
                     shown && !armShown && armGate && allowClearMask && !armFailed,int(result));
                bridge.env->CallVoidMethod(bridge.activity,bridge.passthroughShown,jboolean(shown),
                                           jboolean(armShown),jboolean(armFailed),jboolean(sampling));
                bridge.check();
                previousPassthrough=report;
            }
            if (end.layers==headers && XR_FAILED(result) &&
                result!=XR_ERROR_SESSION_LOST && result!=XR_ERROR_INSTANCE_LOST) {
                if (arms.active()) {
                    WARN("XR rejected arm hint result=%d, continuing without segmentation",int(result));
                    arms.disable();
                    armFailed=true;
                    continue;
                }
                if (armGate && allowClearMask && !armFailed) {
                    WARN("XR rejected arm clear hint result=%d, retrying ordinary passthrough",int(result));
                    allowClearMask=false;
                    continue;
                }
                WARN("XR rejected passthrough result=%d, continuing video",int(result));
                retryPassthroughOnFocus=!focused;
                passthrough.disable();
                continue;
            }
            if (!displayed && end.layerCount) {
                const auto& l=projections[0][0].subImage;
                const auto& r=projections[0][1].subImage;
                INFO("XR VID4 end=%d layers=%u left=%dx%d[%u] right=%dx%d[%u] same=%d",
                     int(result),end.layerCount,l.imageRect.extent.width,l.imageRect.extent.height,l.imageArrayIndex,
                     r.imageRect.extent.width,r.imageRect.extent.height,r.imageArrayIndex,int(l.swapchain==r.swapchain));
            }
            checkResult(result,"xrEndFrame");
            const int64_t submitted=nowNs();
            if (trace) {
                using I=long long;
                std::fprintf(trace,"%d,%lld,%lld,%lld,%lld,%d,%d,%d,%d,%d,%lld,%d,%lld,%lld,%lld,%lld,%u,%d,%d",
                    block,I(begin),I(display),I(sample.start),I(sample.deadline),int(sample.empty),int(sample.retried),
                    int(sample.carried),sample.queued,int(sample.next),I(sample.acquired),int(sample.unsignalled),
                    I(sample.ptsUs),I(picked),I(drawn),I(submitted),end.layerCount,int(end.layerCount && pending),int(focused));
                if (layersTest) std::fprintf(trace,",%lld,%lld,%d,%lld,%lld,%d",I(waitStart),I(waitEnd),
                    profile,I(sample.gpuTag),I(sample.gpuNs),int(fs.shouldRender));
                std::fputc('\n',trace);
                if (++rows%180==0) std::fflush(trace);
                if (rows>=15000 || (firstVideo && submitted-firstVideo>=pacing::traceDuration(trial))) {
                    std::fflush(trace);
                    trace=nullptr;
#ifdef PSVRP_DEBUG_READBACK
                    if (layersTest) renderer.stopLayerTrial();
#endif
                    INFO("XR timing complete rows=%u",rows);
                }
            }
            if (end.layerCount) {
                displayed=true;
                if (end.layerCount==2+uint32_t(hudSubmitted) && !passthrough.active()) ++dualCount;
                if (++videoCount==1) {
                    firstVideo=submitted;
                    bridge.env->CallVoidMethod(bridge.activity,bridge.first);
                    bridge.check();
                }
                {
                    // Arrival measures when both AImages were acquired. Fence readiness
                    // is probed later, so flag observed waits and never infer a GPU timestamp.
                    const jint flags=(pending?1:0)|(focused?2:0)|(sample.unsignalled?4:0)|(renderer.opaqueDrawn()?8:0);
                    bridge.env->CallVoidMethod(bridge.activity,bridge.xrTiming,
                        jlong(display),jlong(waitEnd),jlong(picked),jlong(sample.pairArrived),flags);
                    bridge.check();
                }
                freshCount+=pending;
                pending=false;
            }
            if (!last || submitted-last>=2000000000) {
                INFO("XR submitted=%d fresh=%d reuse=%d periodNs=%lld gazeValid=%d gazeTimed=%d dual=%d handL=%d handR=%d focused=%d presenting=%d roomLayer=%d",
                    videoCount,freshCount,videoCount-freshCount,(long long)fs.predictedDisplayPeriod,gazeSamples,gazeTimed,
                    dualCount,handSamples[0],handSamples[1],focused,presenting,shown);
                last=submitted;
            }
        }
        INFO("XR exit video=%d fresh=%d",videoCount,freshCount);
    }
};

// XHI2 reserves zero for an unavailable reading. An empty value after
// session rollback is readable, but neither an explicit '0' nor '1'.
constexpr int armFlagStatus(const char* value,char expected) {
    if (!value) return 0;
    if ((value[0]!='0' && value[0]!='1') || value[1]) return 3;
    return value[0]==expected?2:1;
}
static_assert(armFlagStatus(nullptr,'0')==0 && armFlagStatus("",'0')==3);
static_assert(armFlagStatus("2",'1')==3 && armFlagStatus("10",'1')==3);
static_assert(armFlagStatus("0",'0')==2 && armFlagStatus("1",'0')==1);
static_assert(armFlagStatus("1",'1')==2 && armFlagStatus("0",'1')==1);
}

extern "C" JNIEXPORT void JNICALL
Java_moe_svr_psvrp_headset_StreamActivity_render(JNIEnv* env,jobject activity,jint predictionMs,jboolean probe,
        jboolean gaze,jboolean hands,jint width,jint height,jint renderWidth,jint renderHeight,jint inner,jint outer,
        jboolean tenBit,jint fps,jstring timingPath,jint compareLayers,
        jboolean controls,jboolean face) {
    try {
        (void)compareLayers;
        Client client(env,activity);
        const VideoLayout video{width,height,renderWidth,renderHeight,inner*.001f,outer*.001f,
                                tenBit==JNI_TRUE};
        client.init(probe,gaze,hands,video,controls,face);
        std::unique_ptr<FILE,decltype(&std::fclose)> trace(nullptr,&std::fclose);
        const auto normal=pacing::defaultMode(fps);
        auto trial=pacing::Trial::None;
#ifdef PSVRP_DEBUG_READBACK
        if (timingPath && normal==pacing::Mode::Balanced) {
            const auto path=env->GetStringUTFChars(timingPath,nullptr);
            require(path!=nullptr,"Timing file path unavailable");
            trace.reset(std::fopen(path,"w"));
            env->ReleaseStringUTFChars(timingPath,path);
            if (!trace) WARN("Cannot open timing file, using default policy");
            else trial=pacing::Trial::Layers;
        }
#else
        (void)timingPath;
#endif
        client.loop(predictionMs,trace.get(),trial,normal,probe);
    } catch (const std::exception& e) {
        WARN("XR failed: %s",e.what());
        if (!env->ExceptionCheck()) env->ThrowNew(env->FindClass("java/lang/IllegalStateException"),e.what());
    }
}

// Only the two status codes leave the headset.
extern "C" JNIEXPORT jint JNICALL
Java_moe_svr_psvrp_headset_HeadsetSetup_maskStatus(JNIEnv*,jobject) {
    auto match=[](const char* key,char expected) {
        const auto* info=__system_property_find(key);
        if (!info) return 0;
        struct Probe { char expected; int status; } probe{expected,0};
        __system_property_read_callback(info,[](void* cookie,const char*,const char* value,uint32_t) {
            auto& p=*static_cast<Probe*>(cookie);
            p.status=armFlagStatus(value,p.expected);
        },&probe);
        return probe.status;
    };
    return match("debug.pxr.seg.mask.canopenbyapp",'0') | match("debug.pxr.seg.mask.enable",'1')<<2;
}
