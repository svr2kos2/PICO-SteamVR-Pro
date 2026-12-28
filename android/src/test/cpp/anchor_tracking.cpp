#include "../../../cpp/anchor_tracking.hpp"
#include "../../../cpp/anchor_delete.hpp"
#include <cassert>
#include <limits>

namespace {
const auto world=reinterpret_cast<XrSpace>(1);
const auto left=reinterpret_cast<XrSpace>(2);
const auto right=reinterpret_cast<XrSpace>(3);
constexpr XrTime ms=1000000;
XrSpaceLocation samples[2]{};
const auto provider=reinterpret_cast<XrSenseDataProviderBD>(4);
const auto handle=reinterpret_cast<XrAnchorBD>(5);
const auto token=reinterpret_cast<XrFutureEXT>(6);
XrUuidEXT actual{};
int submissions=0;
XrResult startStatus=XR_SUCCESS, finishStatus=XR_SUCCESS, operationStatus=XR_SUCCESS;

XrResult XRAPI_CALL uuid(XrAnchorBD h,XrUuidEXT* id) {
    assert(h==handle);
    *id=actual;
    return XR_SUCCESS;
}
XrResult XRAPI_CALL unpersist(XrSenseDataProviderBD p,const XrSpatialAnchorUnpersistInfoBD* info,
                              XrFutureEXT* future) {
    assert(p==provider && info->type==XR_TYPE_SPATIAL_ANCHOR_UNPERSIST_INFO_BD);
    assert(info->location==XR_PERSISTENCE_LOCATION_LOCAL_BD && info->anchor==handle);
    ++submissions;
    if (startStatus==XR_SUCCESS) *future=token;
    return startStatus;
}
XrResult XRAPI_CALL complete(XrSenseDataProviderBD p,XrFutureEXT future,XrFutureCompletionEXT* out) {
    assert(p==provider && future==token && out->type==XR_TYPE_FUTURE_COMPLETION_EXT);
    out->futureResult=operationStatus;
    return finishStatus;
}

void testDelete() {
    AnchorDelete request{};
    XrFutureEXT pending{};
    assert(!request.known({{}}));
    request.target.data[15]=1;
    assert(!request.known({actual}));
    assert(request.known({actual,request.target}));
    assert(!request.start(provider,handle,pending,uuid,unpersist) && !submissions);
    actual=request.target;
    assert(!request.start(provider,XR_NULL_HANDLE,pending,uuid,unpersist) && !submissions);
    startStatus=XR_ERROR_RUNTIME_FAILURE;
    assert(!request.start(provider,handle,pending,uuid,unpersist) && !pending);
    startStatus=XR_SUCCESS;
    for (int attempt=0;attempt<3;++attempt) {
        pending=XR_NULL_FUTURE_EXT;
        assert(request.start(provider,handle,pending,uuid,unpersist));
        assert(submissions==attempt+2 && pending==token);
        finishStatus=attempt==0?XR_ERROR_RUNTIME_FAILURE:XR_SUCCESS;
        operationStatus=attempt==1?XR_ERROR_RUNTIME_FAILURE:XR_SUCCESS;
        assert(request.finish(provider,pending,complete)==(attempt==2));
    }
}
}

XRAPI_ATTR XrResult XRAPI_CALL xrLocateSpace(XrSpace space,XrSpace origin,XrTime t,XrSpaceLocation* out) {
    assert(origin==world && (space==left || space==right));
    assert(t>0 && out->type==XR_TYPE_SPACE_LOCATION);
    *out=samples[space==left?0:1];
    return XR_SUCCESS;
}

int main() {
    testDelete();
    using enum AnchorTracking::State;
    assert(AnchorTracking::aggregate(0,true,Pending)==Pending);
    assert(AnchorTracking::aggregate(0,false,Pending)==Missing);
    assert(AnchorTracking::aggregate(0,true,Missing)==Missing);
    assert(AnchorTracking::aggregate(1,false,Missing)==Tracked);
    assert(AnchorTracking::aggregate(1,true,Tracked)==Tracked);
    assert(AnchorTracking::aggregate(2,false,Tracked)==Tracked);
    assert(AnchorTracking::aggregate(0,true,Tracked)==Pending);
    assert(AnchorTracking::aggregate(129,false,Tracked)==Unavailable);
    for (auto& s:samples) {
        s.locationFlags=15;
        s.pose.orientation.w=1.001f;
    }
    AnchorTracking a,b;
    assert(!a.update(left,world,ms) && !a.visible);
    assert(!a.update(left,world,250*ms) && !a.visible);
    assert(a.update(left,world,251*ms) && a.visible);
    assert(std::abs(a.reference.orientation.w-1.f)<1e-6f);
    assert(!b.update(right,world,251*ms) && !b.visible);
    samples[0].pose.orientation.w=-1;
    samples[0].pose.position.y=.003f;
    assert(!a.update(left,world,501*ms) && a.visible);
    assert(b.update(right,world,501*ms) && b.visible);

    // A previously valid but untracked pose must be withdrawn immediately.
    samples[1].locationFlags=XR_SPACE_LOCATION_POSITION_VALID_BIT | XR_SPACE_LOCATION_ORIENTATION_VALID_BIT;
    assert(b.update(right,world,502*ms) && !b.visible);
    assert(!a.update(left,world,502*ms) && a.visible);
    samples[1].locationFlags=15;
    assert(!b.update(right,world,503*ms) && !b.visible);
    assert(b.update(right,world,753*ms) && b.visible);

    samples[1].pose.position.x=.01f;
    assert(b.update(right,world,800*ms) && !b.visible);
    assert(b.update(right,world,1050*ms) && b.visible);
    samples[1].pose.position.x=std::numeric_limits<float>::quiet_NaN();
    assert(b.update(right,world,1051*ms) && !b.visible);
    samples[0].pose.orientation.w=0;
    assert(a.update(left,world,1051*ms) && !a.visible);
}
