#include "../../../cpp/anchor_tracking.hpp"
#include "../../../cpp/anchor_delete.hpp"
#include "../../../cpp/preview_hud.hpp"
#include "../../../cpp/preview_label.hpp"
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

void testReferenceGeneration() {
    using enum AnchorTracking::State;
    AnchorReports reports;
    const auto frame=reports.generation;
    assert(frame>0);
    // Starting empty, creating an anchor, briefly losing the last one,
    // rediscovering it and deleting it all use the original LOCAL frame.
    for (auto state: {Missing,Tracked,Pending,Tracked,Missing,Tracked,Unavailable}) {
        assert(reports.publish(state,ms));
        assert(!reports.publish(state,2*ms));
        assert(reports.generation==frame);
    }
    reports.invalidate(); // focus lost
    assert(reports.publish(Pending,0));
    reports.invalidate(); // sync suspended and resumed
    assert(reports.publish(Pending,0));
    assert(reports.generation==frame);
    assert(reports.publish(Tracked,ms));
    for (unsigned count:{2u,1u}) {
        reports.next=0; // A UUID was added or removed, another stays visible.
        assert(reports.publish(AnchorTracking::aggregate(count,false,reports.last),2*ms));
        assert(reports.last==Tracked && reports.generation==frame);
    }
    XrEventDataReferenceSpaceChangePending change{};
    change.type=XR_TYPE_EVENT_DATA_REFERENCE_SPACE_CHANGE_PENDING;
    change.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_STAGE;
    assert(!reports.invalidate(&change));
    assert(reports.last==Tracked && reports.generation==frame);
    change.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_LOCAL;
    assert(reports.invalidate(&change));
    assert(reports.last==Pending && reports.generation==frame+1);
    assert(reports.publish(Pending,0));
    // A second recenter during loss of focus is still a real reset.
    assert(reports.invalidate(&change));
    assert(reports.publish(Pending,0));
    assert(reports.generation==frame+2);
    reports.generation=INT32_MAX;
    assert(reports.invalidate(&change));
    assert(reports.publish(Unavailable,0));
    assert(reports.generation==1);
}

void testPreviewLabel() {
    const XrVector3f head{.4f,1.65f,-.7f};
    const auto label=previewLabel({1.2f,2.2f,-2.5f},head,.088f);
    const auto p=label.pose.position;
    const auto normal=rotate(label.pose.orientation,{0,0,1});
    const auto distance=std::hypot(head.x-p.x,head.y-p.y,head.z-p.z);
    auto near=[](XrVector3f a,XrVector3f b) {
        return std::hypot(a.x-b.x,a.y-b.y,a.z-b.z)<1e-5f;
    };
    assert(near({p.x+normal.x*distance,p.y+normal.y*distance,p.z+normal.z*distance},head));
    assert(std::abs(rotate(label.pose.orientation,{1,0,0}).y)<1e-6f);
    // Two canted eyes must reconstruct the same four physical corners.
    for (float side:{-1.f,1.f}) {
        const XrPosef eye{{0,side*std::sin(.04f),0,std::cos(.04f)},
                          {head.x+side*.032f,head.y,head.z}};
        const auto local=previewCompose(previewEyeFromWorld(eye),label.pose);
        for (float x:{-2.4f,2.4f}) for (float y:{-.5f,.5f}) {
            const XrPosef vertex{{0,0,0,1},{x*label.height,y*label.height,0}};
            const auto actual=previewCompose(eye,previewCompose(local,vertex));
            assert(near(actual.position,previewCompose(label.pose,vertex).position));
        }
    }
    const auto above=previewLabel({head.x,3,head.z},head,.088f);
    assert(near(rotate(above.pose.orientation,{0,0,1}),{0,-1,0}));
    assert(previewLabel({2,0,0},{0,0,0},.088f).height==previewLabel({0,0,2},{0,0,0},.088f).height);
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
    testReferenceGeneration();
    testPreviewLabel();
    PreviewExit exit;
    assert(exit.update(ms,true,-1)==0 && !exit.armed);
    assert(exit.update(2*ms,true,0)==0 && exit.armed);
    for (int i=0;i<=15;++i) {
        float progress=exit.update((3+100*i)*ms,true,-.9f);
        assert(std::abs(progress-i/15.f)<1e-5f);
    }
    assert(exit.update(1800*ms,true,-1)==0); // No accumulation across a frame gap.
    assert(exit.update(1850*ms,false,-1)==0 && !exit.armed);
    const XrPosef centre{{0,0,0,1},{0,0,0}};
    XrView eye{XR_TYPE_VIEW,nullptr,centre,{-.8f,.8f,.8f,-.8f}};
    eye.pose.position.x=-.032f;
    const auto card=previewCard(eye,centre);
    assert(card[0].x<0 && card[1].x>0 && card[2].y<0 && card[0].y<card[2].y);
    eye.pose.position.x=.032f;
    assert(previewCard(eye,centre)[0].x<card[0].x);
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
