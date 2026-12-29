#include "../../../cpp/face.hpp"
#include <cassert>
#include <limits>

namespace {
const auto handle=reinterpret_cast<XrFaceTrackerBD>(1);
const auto session=reinterpret_cast<XrSession>(2);
int starts=0,stops=0,reads=0;
int valid=3;
XrResult creation=XR_SUCCESS,result=XR_SUCCESS;
constexpr XrTime display=1'000'000'000;

XrResult XRAPI_CALL create(XrSession s,const XrFaceTrackerCreateInfoBD* info,XrFaceTrackerBD* tracker) {
    assert(s==session && info->type==XR_TYPE_FACE_TRACKER_CREATE_INFO_BD);
    assert(info->mode==XR_FACIAL_SIMULATION_MODE_DEFAULT_BD);
    ++starts;
    if (creation==XR_SUCCESS) *tracker=handle;
    return creation;
}
XrResult XRAPI_CALL destroy(XrFaceTrackerBD f) {
    assert(f==handle);
    ++stops;
    return XR_SUCCESS;
}
XrResult XRAPI_CALL sample(XrFaceTrackerBD f,const XrFacialSimulationDataGetInfoBD* info,XrFacialSimulationDataBD* data) {
    assert(f==handle && info->time==display && data->faceExpressionWeightCount==52);
    ++reads;
    data->isUpperFaceDataValid=(valid&1)!=0;
    data->isLowerFaceDataValid=(valid&2)!=0;
    std::fill_n(data->faceExpressionWeights,52,.5f);
    data->faceExpressionWeights[5]=std::numeric_limits<float>::quiet_NaN();
    data->faceExpressionWeights[6]=std::numeric_limits<float>::infinity();
    data->faceExpressionWeights[7]=-.25f;
    data->faceExpressionWeights[50]=2.f;
    return result;
}

void testLifecycle() {
    FaceTracker tracker;
    auto take=[&](int epoch,int blocked=0) { return tracker.sample(session,display,epoch,blocked); };
    assert(take(3).flags==32); // no extension
    tracker.stop();
    tracker.bind(create,destroy,sample);
    assert(take(2).flags==0 && take(3,16).flags==16 && take(3,64).flags==64);
    assert(starts==0 && reads==0);
    for (valid=0;valid<=3;++valid) {
        const auto a=take(3);
        assert(a.flags==valid && a.epoch==3);
        for (int i=0;i<52;++i) {
            const bool active=valid & (i<19 ? 1 : 2);
            const float expected=(!active || (i>=5 && i<=7)) ? 0 : i==50 ? 1 : .5f;
            assert(a.values[2+i]==expected);
        }
    }
    valid=3;
    assert(starts==1 && stops==0 && reads==4);
    assert(take(3,64).flags==64 && stops==1 && reads==4);
    assert(take(3).flags==3 && starts==2);
    assert(take(3,16).flags==16 && stops==2);
    assert(take(3).flags==3 && starts==3);
    assert(take(4).flags==0 && stops==3);
    creation=XR_ERROR_FEATURE_UNSUPPORTED;
    assert(take(5).flags==32 && take(5).flags==32 && starts==4);
    creation=XR_SUCCESS;
    result=XR_ERROR_PERMISSION_INSUFFICIENT;
    auto error=take(7); // a rapid off / on without a pose between commands
    assert(error.flags==16 && starts==5 && stops==4);
    for (float value:error.values) assert(value==0.f);
    result=XR_SUCCESS;
    assert(take(9).flags==3);
    tracker.stop();
    tracker.stop();
    assert(stops==5);
}

void testGaze() {
    auto gaze=[](XrQuaternionf q,XrTime time=display,int flags=0) {
        FaceSample out{};
        out.flags=flags;
        out.gaze(q,time,display);
        return out;
    };
    const XrQuaternionf forward{0,0,0,1};
    const auto center=gaze(forward,0);
    assert(center.flags==4 && center.values[0]==0 && center.values[1]==0);
    assert(gaze(forward,display-50'000'000).flags==4);
    assert(gaze(forward,display-50'000'001).flags==0);
    assert(gaze(forward,display+50'000'001).flags==0);
    assert(gaze(forward,display,16).flags==16);
    assert(gaze({}).flags==0 && gaze({0,1,0,0}).flags==0);
    auto denied=gaze(forward,display,3);
    denied.values.fill(.5f);
    denied.removeGaze();
    assert(denied.flags==3 && denied.values[0]==0 && denied.values[1]==0);
    for (int i=0;i<52;i++) {
        bool look=(i>=6 && i<=9) || (i>=13 && i<=16);
        assert(denied.values[2+i]==(look ? 0.f : .5f));
    }
    const float angle=std::numbers::pi_v<float>/12;
    for (float sign:{-1.f,1.f}) {
        const float a=sign*std::sin(angle),b=std::cos(angle);
        const auto x=gaze({0,-a,0,b},display,2), y=gaze({a,0,0,b},display,1);
        assert(x.flags==6 && y.flags==5);
        assert(std::abs(x.values[1]-sign*30)<.001f && x.values[0]==0);
        assert(std::abs(y.values[0]+sign*30)<.001f && y.values[1]==0);
    }
}
}

int main() {
    testLifecycle();
    testGaze();
}
