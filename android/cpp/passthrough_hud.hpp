#pragma once
#include "passthrough_follow.hpp"
#include "passthrough_notice.hpp"

// Independent quad: the video can be completely transparent, and the
// arm mask remains the last hint. The runtime owns the Android Surface.
struct PassthroughHud {
    PassthroughNotice notice;
    PassthroughFollow follow;
    XrSpace view{};
    XrTime rebaseAt=0;
    XrCompositionLayerQuad layer{XR_TYPE_COMPOSITION_LAYER_QUAD};
    jobject surface{};
    jmethodID paint{};
    int drawn=-1;
    int64_t lastDraw=0;
    bool disabled=false;

    void init(XrInstance xr,XrSession session,XrSpace head,JNIEnv* env,jobject activity) {
        auto c=env->GetObjectClass(activity);
        paint=env->GetMethodID(c,"paintPassthrough","(Landroid/view/Surface;I)V");
        env->DeleteLocalRef(c);
        if (!paint) {
            env->ExceptionClear();
            WARN("Passthrough HUD callback unavailable");
            return;
        }
        XrSwapchainCreateInfo ci{XR_TYPE_SWAPCHAIN_CREATE_INFO};
        ci.width=384; ci.height=288;
        ci.usageFlags=XR_SWAPCHAIN_USAGE_SAMPLED_BIT|XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT;
        auto create=XR_PROC(xr,xrCreateSwapchainAndroidSurfaceKHR);
        CHECK(create(session,&ci,&layer.subImage.swapchain,&surface));
        require(surface,"Missing passthrough HUD surface");
        view=head;
        layer.eyeVisibility=XR_EYE_VISIBILITY_BOTH;
        layer.layerFlags=XR_COMPOSITION_LAYER_BLEND_TEXTURE_SOURCE_ALPHA_BIT;
        // B3110 reference capture (2592 x 2400): ~182 px wide, centre y ~664.
        // Preserve the 4:3 canvas and binocular depth when sizing the icon.
        layer.size={.264f,.198f};
        layer.subImage.imageRect.extent={int(ci.width),int(ci.height)};
        INFO("XR passthrough HUD ready");
    }
    const XrCompositionLayerBaseHeader* frame(JNIEnv* env,jobject activity,XrSpace world,XrTime display) {
        const auto now=nowNs();
        if (disabled || !surface || !notice.visible(now)) {
            follow.reset();
            return nullptr;
        }
        if (rebaseAt && display>=rebaseAt) {
            follow.reset();
            rebaseAt=0;
        }
        // Use the compositor's display time, independent of PC pose prediction.
        XrSpaceLocation head{XR_TYPE_SPACE_LOCATION};
        if (xrLocateSpace(view,world,display,&head)!=XR_SUCCESS || !valid(head.locationFlags)) {
            follow.reset();
            return nullptr;
        }
        layer.space=world;
        layer.pose=follow.update(head.pose,display);
        // Limit Canvas work during a fast sweep. Always draw the final value.
        if (drawn!=notice.label && (drawn<0 || now-lastDraw>=40'000'000)) {
            env->CallVoidMethod(activity,paint,surface,jint(notice.label));
            if (env->ExceptionCheck()) {
                env->ExceptionClear();
                WARN("XR passthrough HUD draw failed");
                disabled=true;
                return nullptr;
            }
            drawn=notice.label;
            lastDraw=now;
        }
        return reinterpret_cast<const XrCompositionLayerBaseHeader*>(&layer);
    }
    void close() {
        // B3110 releases its borrowed JNI Surface inside xrDestroySwapchain.
        if (layer.subImage.swapchain) xrDestroySwapchain(layer.subImage.swapchain);
        layer.subImage.swapchain=XR_NULL_HANDLE;
        surface=nullptr;
    }
};
