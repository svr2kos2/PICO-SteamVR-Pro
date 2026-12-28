#include "../../../cpp/passthrough.hpp"
#include <cassert>
#include <cstring>
#include <string>

namespace {
std::string events;
bool noLayer=false;
const auto camera=reinterpret_cast<XrPassthroughFB>(1);
const auto layer=reinterpret_cast<XrPassthroughLayerFB>(2);
const auto world=reinterpret_cast<XrSpace>(3);

XrResult XRAPI_CALL create(XrSession,const XrPassthroughCreateInfoFB* ci,XrPassthroughFB* out) {
    assert(ci->type==XR_TYPE_PASSTHROUGH_CREATE_INFO_FB && !ci->flags);
    events+='C';
    *out=camera;
    return XR_SUCCESS;
}
XrResult XRAPI_CALL createLayer(XrSession,const XrPassthroughLayerCreateInfoFB* li,XrPassthroughLayerFB* out) {
    assert(li->type==XR_TYPE_PASSTHROUGH_LAYER_CREATE_INFO_FB && li->passthrough==camera &&
           li->purpose==XR_PASSTHROUGH_LAYER_PURPOSE_RECONSTRUCTION_FB);
    events+='L';
    if (noLayer) return XR_ERROR_RUNTIME_FAILURE;
    *out=layer;
    return XR_SUCCESS;
}
XrResult XRAPI_CALL start(XrPassthroughFB cam) { assert(cam==camera); events+='S'; return XR_SUCCESS; }
XrResult XRAPI_CALL pauseCamera(XrPassthroughFB cam) { assert(cam==camera); events+='s'; return XR_SUCCESS; }
XrResult XRAPI_CALL resume(XrPassthroughLayerFB l) { assert(l==layer); events+='R'; return XR_SUCCESS; }
XrResult XRAPI_CALL pauseLayer(XrPassthroughLayerFB l) { assert(l==layer); events+='r'; return XR_SUCCESS; }
XrResult XRAPI_CALL destroyLayer(XrPassthroughLayerFB l) { assert(l==layer); events+='l'; return XR_SUCCESS; }
XrResult XRAPI_CALL destroy(XrPassthroughFB cam) { assert(cam==camera); events+='c'; return XR_SUCCESS; }
}

XRAPI_ATTR XrResult XRAPI_CALL xrGetInstanceProcAddr(XrInstance,const char* name,PFN_xrVoidFunction* fn) {
#define FAKE(symbol,impl) if (std::strcmp(name,#symbol)==0) { \
    *fn=reinterpret_cast<PFN_xrVoidFunction>(static_cast<PFN_##symbol>(impl)); return XR_SUCCESS; }
    FAKE(xrCreatePassthroughFB,create)
    FAKE(xrDestroyPassthroughFB,destroy)
    FAKE(xrCreatePassthroughLayerFB,createLayer)
    FAKE(xrDestroyPassthroughLayerFB,destroyLayer)
    FAKE(xrPassthroughLayerResumeFB,resume)
    FAKE(xrPassthroughLayerPauseFB,pauseLayer)
    FAKE(xrPassthroughStartFB,start)
    FAKE(xrPassthroughPauseFB,pauseCamera)
#undef FAKE
    return XR_ERROR_FUNCTION_UNSUPPORTED;
}

int main() {
    Passthrough pass;
    auto toggle=[&](bool enable) { return pass.update(XR_NULL_HANDLE,XR_NULL_HANDLE,world,enable); };
    assert(toggle(true)==XR_SUCCESS && !pass.active());
    pass.allow(true);
    assert(toggle(false)==XR_SUCCESS && !pass.active() && events.empty());
    assert(toggle(true)==XR_SUCCESS && pass.active() && events=="CLSR");
    const auto* header=pass.header();
    assert(header->type==XR_TYPE_COMPOSITION_LAYER_PASSTHROUGH_FB && header->space==world);
    assert(reinterpret_cast<const XrCompositionLayerPassthroughFB*>(header)->layerHandle==layer);
    assert(toggle(true)==XR_SUCCESS && events=="CLSR");
    assert(toggle(false)==XR_SUCCESS && !pass.active() && events=="CLSRrs");
    assert(toggle(true)==XR_SUCCESS && pass.active() && events=="CLSRrsSR");
    pass.close();
    pass.close();
    assert(!pass.active() && events=="CLSRrsSRlc");
    noLayer=true;
    events.clear();
    assert(toggle(true)==XR_ERROR_RUNTIME_FAILURE && !pass.active() && events=="CLc");
    assert(toggle(true)==XR_SUCCESS && !pass.active() && events=="CLc");
}
