#define XR_USE_GRAPHICS_API_OPENGL_ES
#include <EGL/egl.h>
#include <GLES3/gl3.h>
#include "common.hpp"
#include "passthrough.hpp"
#include "preview_hud.hpp"
#include "preview_scene.hpp"
#include "spatial_anchor.hpp"
#include <unistd.h>

namespace {
// This context and all swapchains are local to a preview, never shared with
// the Vulkan decoder. Keep EGL current until the scene and XR session are gone.
struct Graphics {
    EGLDisplay display=EGL_NO_DISPLAY;
    EGLContext context=EGL_NO_CONTEXT;
    EGLSurface surface=EGL_NO_SURFACE;
    EGLConfig config{};
    ~Graphics() {
        if (display==EGL_NO_DISPLAY) return;
        eglMakeCurrent(display,EGL_NO_SURFACE,EGL_NO_SURFACE,EGL_NO_CONTEXT);
        if (surface) eglDestroySurface(display,surface);
        if (context) eglDestroyContext(display,context);
        eglTerminate(display);
        eglReleaseThread();
    }
    void init() {
        display=eglGetDisplay(EGL_DEFAULT_DISPLAY);
        require(display!=EGL_NO_DISPLAY && eglInitialize(display,nullptr,nullptr),"Preview EGL display");
        EGLint count{};
        const EGLint spec[]={EGL_SURFACE_TYPE,EGL_PBUFFER_BIT,EGL_RENDERABLE_TYPE,EGL_OPENGL_ES3_BIT,
                             EGL_RED_SIZE,8,EGL_GREEN_SIZE,8,EGL_BLUE_SIZE,8,EGL_ALPHA_SIZE,8,EGL_NONE};
        require(eglChooseConfig(display,spec,&config,1,&count) && count,"Preview EGL config");
        const EGLint ctx[]={EGL_CONTEXT_CLIENT_VERSION,3,EGL_NONE};
        context=eglCreateContext(display,config,EGL_NO_CONTEXT,ctx);
        const EGLint dim[]={EGL_WIDTH,16,EGL_HEIGHT,16,EGL_NONE};
        surface=eglCreatePbufferSurface(display,config,dim);
        require(context && surface && eglMakeCurrent(display,surface,surface,context),"Preview GLES context");
    }
};

struct Eye {
    XrSwapchain swapchain{};
    std::vector<XrSwapchainImageOpenGLESKHR> images;
    GLuint fbo=0,depth=0;
    int width=0,height=0;
    void setup(XrSession session,XrViewConfigurationView size,int64_t format) {
        width=int(size.recommendedImageRectWidth);
        height=int(size.recommendedImageRectHeight);
        XrSwapchainCreateInfo info{XR_TYPE_SWAPCHAIN_CREATE_INFO};
        info.usageFlags=XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT|XR_SWAPCHAIN_USAGE_SAMPLED_BIT;
        info.format=format;
        info.sampleCount=info.faceCount=info.arraySize=info.mipCount=1;
        info.width=width;
        info.height=height;
        CHECK(xrCreateSwapchain(session,&info,&swapchain));
        uint32_t n=0;
        CHECK(xrEnumerateSwapchainImages(swapchain,0,&n,nullptr));
        images.resize(n,{XR_TYPE_SWAPCHAIN_IMAGE_OPENGL_ES_KHR});
        CHECK(xrEnumerateSwapchainImages(swapchain,n,&n,reinterpret_cast<XrSwapchainImageBaseHeader*>(images.data())));
        glGenFramebuffers(1,&fbo);
        glGenRenderbuffers(1,&depth);
        glBindRenderbuffer(GL_RENDERBUFFER,depth);
        glRenderbufferStorage(GL_RENDERBUFFER,GL_DEPTH_COMPONENT24,width,height);
        glBindFramebuffer(GL_FRAMEBUFFER,fbo);
        glFramebufferRenderbuffer(GL_FRAMEBUFFER,GL_DEPTH_ATTACHMENT,GL_RENDERBUFFER,depth);
        glBindFramebuffer(GL_FRAMEBUFFER,0);
    }
    void begin(bool room) {
        uint32_t index{};
        XrSwapchainImageAcquireInfo acquire{XR_TYPE_SWAPCHAIN_IMAGE_ACQUIRE_INFO};
        CHECK(xrAcquireSwapchainImage(swapchain,&acquire,&index));
        XrSwapchainImageWaitInfo wait{XR_TYPE_SWAPCHAIN_IMAGE_WAIT_INFO,nullptr,XR_INFINITE_DURATION};
        CHECK(xrWaitSwapchainImage(swapchain,&wait));
        glBindFramebuffer(GL_FRAMEBUFFER,fbo);
        glFramebufferTexture2D(GL_FRAMEBUFFER,GL_COLOR_ATTACHMENT0,GL_TEXTURE_2D,images.at(index).image,0);
        require(glCheckFramebufferStatus(GL_FRAMEBUFFER)==GL_FRAMEBUFFER_COMPLETE,"Preview framebuffer");
        glViewport(0,0,width,height);
        glDepthMask(GL_TRUE);
        if (room) glClearColor(0,0,0,0);
        else glClearColor(.045f,.075f,.115f,1);
        glClear(GL_COLOR_BUFFER_BIT|GL_DEPTH_BUFFER_BIT);
    }
    void finish(const XrView& view,XrCompositionLayerProjectionView& out) {
        const GLenum discard=GL_DEPTH_ATTACHMENT;
        glInvalidateFramebuffer(GL_FRAMEBUFFER,1,&discard);
        glBindFramebuffer(GL_FRAMEBUFFER,0);
        glFlush();
        XrSwapchainImageReleaseInfo release{XR_TYPE_SWAPCHAIN_IMAGE_RELEASE_INFO};
        CHECK(xrReleaseSwapchainImage(swapchain,&release));
        out={XR_TYPE_COMPOSITION_LAYER_PROJECTION_VIEW,nullptr,view.pose,view.fov,
             {swapchain,{{0,0},{width,height}},0}};
    }
    void close() {
        if (fbo) glDeleteFramebuffers(1,&fbo);
        if (depth) glDeleteRenderbuffers(1,&depth);
        if (swapchain) xrDestroySwapchain(swapchain);
    }
};

struct Hud {
    GLuint program=0,texture=0;
    GLint vertices=-1,progress=-1;
    jmethodID upload{};
    int status=-1;
    void init(JNIEnv* env,jclass cls) {
        upload=env->GetMethodID(cls,"previewLabel","(ZZ)V");
        require(upload,"Preview label callback");
        program=glCreateProgram();
        auto attach=[&](GLenum kind,const char* src) {
            GLuint shader=glCreateShader(kind);
            glShaderSource(shader,1,&src,nullptr);
            glCompileShader(shader);
            glAttachShader(program,shader);
            glDeleteShader(shader);
        };
        attach(GL_VERTEX_SHADER,R"(#version 300 es
            uniform vec2 corners[4];
            out vec2 uv;
            void main() {
                gl_Position=vec4(corners[gl_VertexID],0.,1.);
                uv=vec2(float(gl_VertexID & 1),1.-float(gl_VertexID >> 1));
            })");
        attach(GL_FRAGMENT_SHADER,R"(#version 300 es
            precision mediump float;
            in vec2 uv;
            uniform float held;
            uniform sampler2D label;
            out vec4 color;
            void main() {
                color=texture(label,uv);
                if(uv.y>.92 && uv.y<.96 && uv.x>.04 && uv.x<.04+.92*held)
                    color=vec4(.34,.97,.82,1.);
            })");
        glLinkProgram(program);
        GLint ok=0;
        glGetProgramiv(program,GL_LINK_STATUS,&ok);
        require(ok,"Preview HUD shader");
        vertices=glGetUniformLocation(program,"corners[0]");
        progress=glGetUniformLocation(program,"held");
        glGenTextures(1,&texture);
        glBindTexture(GL_TEXTURE_2D,texture);
        glTexParameteri(GL_TEXTURE_2D,GL_TEXTURE_MIN_FILTER,GL_LINEAR);
        glTexParameteri(GL_TEXTURE_2D,GL_TEXTURE_MAG_FILTER,GL_LINEAR);
        glTexParameteri(GL_TEXTURE_2D,GL_TEXTURE_WRAP_S,GL_CLAMP_TO_EDGE);
        glTexParameteri(GL_TEXTURE_2D,GL_TEXTURE_WRAP_T,GL_CLAMP_TO_EDGE);
    }
    void update(JNIEnv* env,jobject activity,bool located,bool room) {
        const int next=int(located)+2*int(room);
        if (status==next) return;
        INFO("Anchor preview located=%d passthrough=%d",located,room);
        glActiveTexture(GL_TEXTURE0);
        glBindTexture(GL_TEXTURE_2D,texture);
        env->CallVoidMethod(activity,upload,jboolean(located),jboolean(room));
        require(!env->ExceptionCheck(),"Preview label");
        status=next;
    }
    void draw(const XrView& eye,const XrPosef& head,float held) const {
        glBindVertexArray(0);
        glDisable(GL_DEPTH_TEST);
        glDisable(GL_CULL_FACE);
        glEnable(GL_BLEND);
        glBlendFunc(GL_ONE,GL_ONE_MINUS_SRC_ALPHA);
        glUseProgram(program);
        glActiveTexture(GL_TEXTURE0);
        glBindTexture(GL_TEXTURE_2D,texture);
        const auto card=previewCard(eye,head);
        glUniform2fv(vertices,4,&card[0].x);
        glUniform1f(progress,held);
        glDrawArrays(GL_TRIANGLE_STRIP,0,4);
        glDisable(GL_BLEND);
    }
    ~Hud() {
        if (texture) glDeleteTextures(1,&texture);
        if (program) glDeleteProgram(program);
    }
};

struct Preview {
    JNIEnv* env;
    jobject activity;
    Graphics gl;
    XrInstance xr{};
    XrSession session{};
    XrSpace world{},head{};
    Eye eyes[2];
    XrEnvironmentBlendMode opaque{},roomBlend{};
    Passthrough room;
    SpatialAnchors anchors;
    PreviewExit exit;
    bool running=false,focused=false,visible=false,shown=false;
    jmethodID stop{};

    Preview(JNIEnv* e,jobject a):env(e),activity(a) {}
    ~Preview() {
        anchors.close();
        room.close();
        for (auto& eye:eyes) eye.close();
        if (head) xrDestroySpace(head);
        if (world) xrDestroySpace(world);
        if (session) xrDestroySession(session);
        if (xr) xrDestroyInstance(xr);
    }

    void init(const XrUuidEXT& target) {
        JavaVM* vm=nullptr;
        env->GetJavaVM(&vm);
        XrLoaderInitInfoAndroidKHR loader{XR_TYPE_LOADER_INIT_INFO_ANDROID_KHR,nullptr,vm,activity};
        CHECK(XR_PROC(XR_NULL_HANDLE,xrInitializeLoaderKHR)(
            reinterpret_cast<const XrLoaderInitInfoBaseHeaderKHR*>(&loader)));
        uint32_t n=0;
        CHECK(xrEnumerateInstanceExtensionProperties(nullptr,0,&n,nullptr));
        std::vector<XrExtensionProperties> list(n,{XR_TYPE_EXTENSION_PROPERTIES});
        CHECK(xrEnumerateInstanceExtensionProperties(nullptr,n,&n,list.data()));
        std::vector<const char*> extensions{XR_KHR_ANDROID_CREATE_INSTANCE_EXTENSION_NAME,
                                           XR_KHR_OPENGL_ES_ENABLE_EXTENSION_NAME};
        require(anchors.configure(env,activity,list,extensions,&target),"当前设备不支持空间锚点");
        bool passthrough=std::any_of(list.begin(),list.end(),[](auto& ext){
            return !strcmp(ext.extensionName,XR_FB_PASSTHROUGH_EXTENSION_NAME);
        });
        if (passthrough) extensions.push_back(XR_FB_PASSTHROUGH_EXTENSION_NAME);
        XrInstanceCreateInfoAndroidKHR android{XR_TYPE_INSTANCE_CREATE_INFO_ANDROID_KHR,nullptr,vm,activity};
        XrInstanceCreateInfo info{XR_TYPE_INSTANCE_CREATE_INFO,&android};
        strcpy(info.applicationInfo.applicationName,"PICO SteamVR Pro");
        info.applicationInfo.apiVersion=XR_MAKE_VERSION(1,0,34);
        info.enabledExtensionCount=extensions.size();
        info.enabledExtensionNames=extensions.data();
        XrResult result=XR_ERROR_EXTENSION_NOT_PRESENT;
        for (int i=0;i<3 && result==XR_ERROR_EXTENSION_NOT_PRESENT;++i) result=xrCreateInstance(&info,&xr);
        if (XR_FAILED(result) && passthrough) {
            passthrough=false;
            --info.enabledExtensionCount;
            result=xrCreateInstance(&info,&xr);
        }
        checkResult(result,"Preview xrCreateInstance");
        XrSystemGetInfo sys{XR_TYPE_SYSTEM_GET_INFO,nullptr,XR_FORM_FACTOR_HEAD_MOUNTED_DISPLAY};
        XrSystemId system{};
        CHECK(xrGetSystem(xr,&sys,&system));
        CHECK(xrEnumerateEnvironmentBlendModes(xr,system,stereo,0,&n,nullptr));
        require(n,"No preview blend modes");
        std::vector<XrEnvironmentBlendMode> modes(n);
        CHECK(xrEnumerateEnvironmentBlendModes(xr,system,stereo,n,&n,modes.data()));
        opaque=roomBlend=modes.front();
        for (auto m:modes) {
            if (m==XR_ENVIRONMENT_BLEND_MODE_OPAQUE) opaque=m;
            if (m==XR_ENVIRONMENT_BLEND_MODE_ALPHA_BLEND) roomBlend=m;
        }
        room.allow(passthrough);
        XrGraphicsRequirementsOpenGLESKHR requirements{XR_TYPE_GRAPHICS_REQUIREMENTS_OPENGL_ES_KHR};
        CHECK(XR_PROC(xr,xrGetOpenGLESGraphicsRequirementsKHR)(xr,system,&requirements));
        gl.init();
        XrGraphicsBindingOpenGLESAndroidKHR binding{XR_TYPE_GRAPHICS_BINDING_OPENGL_ES_ANDROID_KHR,
                                                   nullptr,gl.display,gl.config,gl.context};
        XrSessionCreateInfo si{XR_TYPE_SESSION_CREATE_INFO,&binding,0,system};
        CHECK(xrCreateSession(xr,&si,&session));
        anchors.init(xr,session,true);
        XrReferenceSpaceCreateInfo space{XR_TYPE_REFERENCE_SPACE_CREATE_INFO,nullptr,XR_REFERENCE_SPACE_TYPE_LOCAL,identity};
        CHECK(xrCreateReferenceSpace(session,&space,&world));
        space.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_VIEW;
        CHECK(xrCreateReferenceSpace(session,&space,&head));
        CHECK(xrEnumerateSwapchainFormats(session,0,&n,nullptr));
        std::vector<int64_t> formats(n);
        CHECK(xrEnumerateSwapchainFormats(session,n,&n,formats.data()));
        auto supports=[&](int64_t f){return std::find(formats.begin(),formats.end(),f)!=formats.end();};
        const int64_t format=supports(GL_RGBA8)?GL_RGBA8:GL_SRGB8_ALPHA8;
        require(supports(format),"Preview color format");
        XrViewConfigurationView sizes[2]{{XR_TYPE_VIEW_CONFIGURATION_VIEW},{XR_TYPE_VIEW_CONFIGURATION_VIEW}};
        CHECK(xrEnumerateViewConfigurationViews(xr,system,stereo,2,&n,sizes));
        require(n==2,"Preview stereo view count");
        for (int i=0;i<2;++i) eyes[i].setup(session,sizes[i],format);
    }
    bool events() {
        for (;;) {
            XrEventDataBuffer event{XR_TYPE_EVENT_DATA_BUFFER};
            auto result=xrPollEvent(xr,&event);
            if (result==XR_EVENT_UNAVAILABLE) return true;
            CHECK(result);
            if (event.type==XR_TYPE_EVENT_DATA_INSTANCE_LOSS_PENDING) return false;
            if (event.type==XR_TYPE_EVENT_DATA_REFERENCE_SPACE_CHANGE_PENDING) {
                const auto& change=*reinterpret_cast<XrEventDataReferenceSpaceChangePending*>(&event);
                if (change.referenceSpaceType==XR_REFERENCE_SPACE_TYPE_LOCAL) anchors.invalidate(change.changeTime);
            }
            if (event.type!=XR_TYPE_EVENT_DATA_SESSION_STATE_CHANGED) continue;
            const auto state=reinterpret_cast<XrEventDataSessionStateChanged*>(&event)->state;
            INFO("Anchor preview XR state=%d",int(state));
            if (focused && state!=XR_SESSION_STATE_FOCUSED) anchors.invalidate();
            focused=state==XR_SESSION_STATE_FOCUSED;
            visible=focused || state==XR_SESSION_STATE_VISIBLE;
            if (state==XR_SESSION_STATE_READY && !running) {
                XrSessionBeginInfo begin{XR_TYPE_SESSION_BEGIN_INFO,nullptr,stereo};
                CHECK(xrBeginSession(session,&begin));
                running=true;
            } else if (state==XR_SESSION_STATE_STOPPING && running) {
                room.close();
                CHECK(xrEndSession(session));
                running=false;
                if (shown) return false;
            } else if (state==XR_SESSION_STATE_EXITING || state==XR_SESSION_STATE_LOSS_PENDING) return false;
        }
    }
    void run(PreviewScene& scene) {
        Hud hud;
        auto cls=env->GetObjectClass(activity);
        stop=env->GetMethodID(cls,"previewStopping","(Z)Z");
        require(stop,"Preview exit callback");
        hud.init(env,cls);
        env->DeleteLocalRef(cls);
        INFO("Anchor preview ready eye=%dx%d",eyes[0].width,eyes[0].height);
        const auto deadline=nowNs()+15000000000LL;
        unsigned submitted=0;
        while (!env->CallBooleanMethod(activity,stop,jboolean(shown)) && events()) {
            require(!env->ExceptionCheck(),"Preview activity");
            require(shown || nowNs()<deadline,"预览启动超时");
            if (!running) { usleep(10000); continue; }
            XrFrameWaitInfo wait{XR_TYPE_FRAME_WAIT_INFO};
            XrFrameState frame{XR_TYPE_FRAME_STATE};
            CHECK(xrWaitFrame(session,&wait,&frame));
            const auto t=frame.predictedDisplayTime;
            XrFrameBeginInfo begin{XR_TYPE_FRAME_BEGIN_INFO};
            CHECK(xrBeginFrame(session,&begin));
            XrCompositionLayerProjectionView projection[2]{};
            XrCompositionLayerProjection layer{XR_TYPE_COMPOSITION_LAYER_PROJECTION,nullptr,
                XR_COMPOSITION_LAYER_BLEND_TEXTURE_SOURCE_ALPHA_BIT,world,2,projection};
            const XrCompositionLayerBaseHeader* layers[2]{room.header(),
                reinterpret_cast<const XrCompositionLayerBaseHeader*>(&layer)};
            XrFrameEndInfo end{XR_TYPE_FRAME_END_INFO,nullptr,t,opaque,0,nullptr};
            float held=0;
            // PICO's launcher can take focus without hiding the XR scene.
            // Keep presenting, but suspend localization and exit gestures until focus returns.
            if (XR_FAILED(room.update(xr,session,world,visible))) WARN("Preview passthrough unavailable");
            anchors.tick(world,head,t,focused);
            require(anchors.available(),"空间定位不可用，请检查系统空间数据权限");
            XrViewLocateInfo info{XR_TYPE_VIEW_LOCATE_INFO,nullptr,stereo,t,world};
            XrViewState state{XR_TYPE_VIEW_STATE};
            XrView views[2]{{XR_TYPE_VIEW},{XR_TYPE_VIEW}};
            uint32_t count=0;
            XrSpaceLocation centre{XR_TYPE_SPACE_LOCATION};
            constexpr auto validViews=XR_VIEW_STATE_POSITION_VALID_BIT|XR_VIEW_STATE_ORIENTATION_VALID_BIT;
            if (frame.shouldRender && visible &&
                xrLocateViews(session,&info,&state,2,&count,views)==XR_SUCCESS &&
                count==2 && (state.viewStateFlags&validViews)==validViews &&
                xrLocateSpace(head,world,t,&centre)==XR_SUCCESS && valid(centre.locationFlags)) {
                const auto forward=rotate(centre.pose.orientation,{0,0,-1});
                held=exit.update(t,focused && (centre.locationFlags&XR_SPACE_LOCATION_ORIENTATION_TRACKED_BIT),forward.y);
                XrPosef pose{};
                const bool located=focused && anchors.previewPose(pose);
                hud.update(env,activity,located,room.active());
                if (located) scene.prepare(pose,centre.pose.position);
                for (int i=0;i<2;++i) {
                    eyes[i].begin(room.active());
                    if (located) scene.draw(views[i]);
                    hud.draw(views[i],centre.pose,held);
                    eyes[i].finish(views[i],projection[i]);
                }
                end.environmentBlendMode=room.active()?roomBlend:opaque;
                end.layerCount=room.active()?2:1;
                end.layers=room.active()?layers:layers+1;
            } else exit.update(t,false,0);
            auto result=xrEndFrame(session,&end);
            if (XR_FAILED(result) && room.active() && end.layerCount==2) {
                WARN("Preview compositor rejected passthrough: %d",int(result));
                room.disable();
                continue;
            }
            checkResult(result,"Preview xrEndFrame");
            if (end.layerCount && (++submitted==1 || submitted%300==0))
                INFO("Anchor preview frames=%u layers=%u GL=%x",submitted,end.layerCount,glGetError());
            shown=shown || end.layerCount>0;
            if (held>=1.f) break;
        }
        INFO("Anchor preview finished frames=%u",submitted);
    }
};
}

extern "C" JNIEXPORT void JNICALL
Java_moe_svr_psvrp_headset_StreamActivity_renderAnchor(JNIEnv* env,jobject activity,jbyteArray uuid,
                                                         jfloatArray transforms,jobjectArray labels) {
    try {
        const int n=env->GetArrayLength(labels);
        require(n<=128 && env->GetArrayLength(uuid)==16 && env->GetArrayLength(transforms)==7*n,
                "Invalid preview data");
        XrUuidEXT target{};
        env->GetByteArrayRegion(uuid,0,16,reinterpret_cast<jbyte*>(target.data));
        std::vector<XrPosef> stations;
        std::vector<std::string> serials;
        for (int i=0;i<n;++i) {
            float v[7]{};
            env->GetFloatArrayRegion(transforms,7*i,7,v);
            stations.push_back({{v[3],v[4],v[5],v[6]},{v[0],v[1],v[2]}});
            auto label=static_cast<jstring>(env->GetObjectArrayElement(labels,i));
            auto text=env->GetStringUTFChars(label,nullptr);
            require(text,"Station label");
            serials.emplace_back(text);
            env->ReleaseStringUTFChars(label,text);
            env->DeleteLocalRef(label);
        }
        Preview preview(env,activity);
        preview.init(target);
        PreviewScene scene;
        scene.init(env,activity,stations,serials);
        preview.run(scene);
    } catch (const std::exception& error) {
        WARN("Anchor preview failed: %s",error.what());
        if (!env->ExceptionCheck()) env->ThrowNew(env->FindClass("java/lang/IllegalStateException"),error.what());
    }
}
