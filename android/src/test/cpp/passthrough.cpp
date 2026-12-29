#include "../../../cpp/passthrough.hpp"
#include "../../../cpp/arm_layer.hpp"
#include <cassert>
#include <cstring>
#include <string>

namespace {
std::string events;
bool noLayer=false;
bool failNotify=false;
bool failStop=false;
uint64_t previous=0x500000;
XrResult armStatus(XrSession,XrBool32 active) {
    events+=active?'A':'a';
    if (!active && failStop) return XR_ERROR_RUNTIME_FAILURE;
    return XR_SUCCESS;
}
XrResult notify(XrSession,uint64_t serial,uint64_t module) {
    assert(serial==previous+1);
    previous=serial;
    assert(module==0x0003000200010001ULL || module==0x0003000100010001ULL);
    events+=module==0x0003000200010001ULL?'2':'1';
    return failNotify?XR_ERROR_RUNTIME_FAILURE:XR_SUCCESS;
}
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
    events.clear();
    ArmLayer arms;
    auto checkMask=[&](int64_t time,bool enabled) {
        const auto* hint=arms.header(time);
        assert(uint32_t(hint->type)==0x4786a3cf);
        const auto* mask=static_cast<const XrBaseInStructure*>(hint->next);
        assert(mask && uint32_t(mask->type)==0x4786a3d3);
        const auto* bytes=reinterpret_cast<const uint8_t*>(mask);
        float opacity;
        int64_t stamp;
        std::memcpy(&opacity,bytes+32,sizeof(opacity));
        std::memcpy(&stamp,bytes+40,sizeof(stamp));
        assert(bytes[16]==uint8_t(enabled) && opacity==float(enabled) && stamp==time);
    };
    checkMask(0,false);
    arms.tick(true,0);
    assert(!arms.active());
    arms.bind(XR_NULL_HANDLE,armStatus,notify);
    arms.tick(false,0);
    assert(events.empty());
    arms.tick(true,1);
    assert(arms.active() && events=="A21");
    checkMask(1,true);
    arms.tick(true,50'000'000);
    assert(events=="A21");
    arms.tick(true,50'000'001);
    arms.tick(true,1'000'000'001);
    assert(events=="A2121A21");
    arms.tick(false,1'100'000'000);
    arms.stop();
    assert(!arms.active() && arms.available() && events=="A2121A21a");
    checkMask(1'100'000'001,false);
    arms.tick(true,1'100'000'002);
    checkMask(1'100'000'003,true);
    failStop=true;
    assert(arms.stop()==XR_ERROR_RUNTIME_FAILURE);
    checkMask(1'100'000'004,false);
    failStop=false;
    assert(arms.stop()==XR_SUCCESS);
    assert(arms.stop()==XR_SUCCESS && events=="A2121A21aA21aa");
    events.clear();
    failNotify=true;
    arms.tick(true,1'110'000'000);
    arms.tick(true,1'120'000'000);
    assert(!arms.active() && !arms.available() && events=="A2a");
}
