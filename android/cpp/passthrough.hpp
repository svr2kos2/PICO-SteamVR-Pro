#pragma once
#include <openxr/openxr.h>
#include <type_traits>

// Owned exclusively by the XR thread. Resolve and create the reconstruction
// layer on the first explicit request, never during a normal opaque stream.
class Passthrough {
    XrPassthroughFB camera{};
    XrCompositionLayerPassthroughFB layer{};
    PFN_xrDestroyPassthroughFB destroy{};
    PFN_xrDestroyPassthroughLayerFB destroyLayer{};
    PFN_xrPassthroughLayerResumeFB resume{};
    PFN_xrPassthroughLayerPauseFB pause{};
    PFN_xrPassthroughStartFB startCamera{};
    PFN_xrPassthroughPauseFB pauseCamera{};
    bool running=false;
    bool available=false;

    XrResult create(XrInstance xr,XrSession session,XrSpace space) {
        PFN_xrCreatePassthroughFB createCamera{};
        PFN_xrCreatePassthroughLayerFB createLayer{};
        auto load=[&](const char* name,auto& function) {
            PFN_xrVoidFunction fn{};
            if (XR_FAILED(xrGetInstanceProcAddr(xr,name,&fn)) || !fn) return false;
            function=reinterpret_cast<std::remove_reference_t<decltype(function)>>(fn);
            return true;
        };
        if (!load("xrCreatePassthroughFB",createCamera) || !load("xrDestroyPassthroughFB",destroy) ||
            !load("xrCreatePassthroughLayerFB",createLayer) || !load("xrDestroyPassthroughLayerFB",destroyLayer) ||
            !load("xrPassthroughLayerResumeFB",resume) || !load("xrPassthroughLayerPauseFB",pause) ||
            !load("xrPassthroughStartFB",startCamera) || !load("xrPassthroughPauseFB",pauseCamera))
            return XR_ERROR_FUNCTION_UNSUPPORTED;

        XrPassthroughCreateInfoFB ci{};
        ci.type=XR_TYPE_PASSTHROUGH_CREATE_INFO_FB;
        const auto result=createCamera(session,&ci,&camera);
        if (XR_FAILED(result)) return result;
        XrPassthroughLayerCreateInfoFB li{};
        li.type=XR_TYPE_PASSTHROUGH_LAYER_CREATE_INFO_FB;
        li.passthrough=camera;
        li.purpose=XR_PASSTHROUGH_LAYER_PURPOSE_RECONSTRUCTION_FB;
        layer.type=XR_TYPE_COMPOSITION_LAYER_PASSTHROUGH_FB;
        layer.space=space;
        return createLayer(session,&li,&layer.layerHandle);
    }

    XrResult run(XrInstance xr,XrSession session,XrSpace space,bool enable) {
        if (!enable) {
            const auto result=pause(layer.layerHandle);
            if (XR_FAILED(result)) return result;
            return pauseCamera(camera);
        }
        if (!camera) {
            const auto result=create(xr,session,space);
            if (XR_FAILED(result)) return result;
        }
        const auto result=startCamera(camera);
        if (XR_FAILED(result)) return result;
        return resume(layer.layerHandle);
    }
public:
    void allow(bool extension) { available=extension; }
    bool active() const { return running; }
    const XrCompositionLayerBaseHeader* header() const {
        return reinterpret_cast<const XrCompositionLayerBaseHeader*>(&layer);
    }
    XrResult update(XrInstance xr,XrSession session,XrSpace space,bool enable) {
        if (!available || enable==running) return XR_SUCCESS;
        const auto result=run(xr,session,space,enable);
        if (XR_FAILED(result)) disable();
        else running=enable;
        return result;
    }
    void close() {
        if (layer.layerHandle) destroyLayer(layer.layerHandle);
        if (camera) destroy(camera);
        layer={};
        camera=XR_NULL_HANDLE;
        running=false;
    }
    void disable() { close(); available=false; }
};
