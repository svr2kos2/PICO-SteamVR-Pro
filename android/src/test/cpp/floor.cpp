#include "../../../cpp/floor.hpp"
#include <cassert>
#include <limits>
#include <vector>

namespace {
constexpr XrTime ms=1000000;
const auto raw=reinterpret_cast<XrSpace>(1);
const auto shifted=reinterpret_cast<XrSpace>(2);
const auto local=reinterpret_cast<XrSpace>(3);
const auto stage=reinterpret_cast<XrSpace>(4);
const auto head=reinterpret_cast<XrSpace>(5);
bool floorValid=true,stageValid=true,tilted=false;
bool headValid=true;
float floorY=-1.65f,stageY=-1.71f,origin{};
int reads=0,closes=0,reports=0,headReads=0;
XrTime localAt{},stageAt{},headAt{};
Floor::Diagnostic last;
void observe(const Floor::Diagnostic& d) {
    assert(localAt==d.time && stageAt==d.time && headAt==d.time);
    ++reports;
    last=d;
}
}
XRAPI_ATTR XrResult XRAPI_CALL xrCreateReferenceSpace(XrSession,const XrReferenceSpaceCreateInfo* info,XrSpace* out) {
    assert(info->type==XR_TYPE_REFERENCE_SPACE_CREATE_INFO);
    if (info->referenceSpaceType==XR_REFERENCE_SPACE_TYPE_LOCAL_FLOOR_EXT) *out=local;
    else if (info->referenceSpaceType==XR_REFERENCE_SPACE_TYPE_STAGE) *out=stage;
    else {
        assert(info->referenceSpaceType==XR_REFERENCE_SPACE_TYPE_LOCAL);
        assert(info->poseInReferenceSpace.position.x==0 && info->poseInReferenceSpace.position.z==0);
        assert(info->poseInReferenceSpace.orientation.w==1);
        origin=info->poseInReferenceSpace.position.y;
        *out=shifted;
    }
    return XR_SUCCESS;
}
XRAPI_ATTR XrResult XRAPI_CALL xrLocateSpace(XrSpace source,XrSpace world,XrTime t,XrSpaceLocation* p) {
    assert(source==local || source==stage || source==head);
    ++reads;
    if (world==raw) {
        if (source==local) localAt=t;
        if (source==stage) stageAt=t;
    }
    if (source==head) {
        assert(world==raw);
        ++headReads;
        headAt=t;
        p->pose.position.y=-.09f;
        p->pose.orientation={.6f,0,0,.8f}; // A tilted HMD is valid.
        p->locationFlags=XR_SPACE_LOCATION_ORIENTATION_VALID_BIT;
        if (headValid) p->locationFlags|=XR_SPACE_LOCATION_POSITION_VALID_BIT;
        return XR_SUCCESS;
    }
    if ((source==local && !floorValid) || (source==stage && !stageValid)) return XR_ERROR_RUNTIME_FAILURE;
    p->pose.position={3,(source==local?floorY:stageY)-(world==raw?0:origin),-4};
    p->pose.orientation=tilted?XrQuaternionf{1,0,0,0}:XrQuaternionf{0,1,0,0};
    p->locationFlags=XR_SPACE_LOCATION_POSITION_VALID_BIT|XR_SPACE_LOCATION_ORIENTATION_VALID_BIT;
    return XR_SUCCESS;
}
XRAPI_ATTR XrResult XRAPI_CALL xrDestroySpace(XrSpace) { ++closes; return XR_SUCCESS; }

static void diagnostics() {
    Floor f;
    f.init({},true);
    f.observe(head,observe);
    XrSpace world=raw;
    floorValid=stageValid=true;
    floorY=-1.650f;
    stageY=-1.139f;
    assert(f.initial({},world,ms) && world==shifted);
    assert(reports==1 && last.source==1 && last.initialY==floorY && last.shift==0);
    assert(last.head.valid() && last.localFloor.valid() && last.stage.valid());
    assert(std::abs(last.stage.y-last.localFloor.y-.511f)<1e-5f);
    assert(std::abs(last.head.y-last.localFloor.y-1.560f)<1e-5f);
    assert(std::abs(last.head.y-last.stage.y-1.049f)<1e-5f);
    assert(!f.poll(world,ms));
    const int afterStartup=reads;
    for (int i=2;i<1001;++i) assert(!f.poll(world,i*ms));
    assert(reads==afterStartup && reports==1);
    assert(!f.poll(world,1001*ms) && headReads==1 && reports==1);

    // Only STAGE moved. Report the conflict without changing POS1 or XFL1.
    stageY-=.1f;
    headValid=false;
    assert(!f.poll(world,2001*ms) && reports==2);
    assert(last.stage.y==stageY && last.localFloor.y==floorY && last.source==1 && last.shift==0);
    assert(!last.head.valid() && last.head.flags==XR_SPACE_LOCATION_ORIENTATION_VALID_BIT);
    XrEventDataReferenceSpaceChangePending event{};
    event.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_STAGE;
    event.changeTime=2200*ms;
    assert(!f.changed(event) && !f.poll(world,2250*ms) && reports==2);
    assert(!f.poll(world,2300*ms) && reports==3 && last.time==2300*ms);

    // Both unavailable, then a new valid height. Every sample is in raw
    // LOCAL. The initial translation is applied once and never accumulated.
    floorValid=stageValid=false;
    headValid=true;
    f.refresh();
    assert(!f.poll(world,2400*ms) && !last.localFloor.valid() && !last.stage.valid());
    assert(f.poll(world,4900*ms) && last.source==0 && last.shift==0);
    floorValid=true;
    floorY=-1.139f;
    assert(!f.poll(world,5000*ms) && f.poll(world,5200*ms));
    assert(last.localFloor.y==floorY && last.initialY==-1.650f && last.source==1);
    assert(std::abs(last.shift+.511f)<1e-5f && last.head.valid() && !last.stage.valid());
    assert(headReads==reports);
    f.close();

    // No initial floor leaves the unshifted LOCAL owned by the caller.
    Floor missing;
    missing.init({},true);
    missing.observe(head,observe);
    floorValid=false;
    world=raw;
    assert(!missing.initial({},world,ms) && world==raw);
    assert(last.initialY==0 && last.source==0 && !last.localFloor.valid() && !last.stage.valid());
    stageValid=true;
    assert(!missing.poll(world,100*ms) && missing.poll(world,300*ms));
    assert(last.source==2 && last.stage.y==stageY && last.initialY==0 && last.shift==-stageY);
    const int before=closes;
    missing.close();
    assert(closes==before+2);
}

static void planeCheck() {
    struct Plane { float y,width,height; };
    using Scan=std::vector<Plane>;
    const Scan stable{{-1.148f,3.39f,1.94f}};
    Floor f;
    f.init({},true);
    XrSpace world=raw;
    floorValid=stageValid=true;
    stageY=floorY=-1.65f;
    assert(f.initial({},world,ms) && !f.poll(world,ms));
    assert(world==shifted && f.planeSpace(world)==raw);
    assert(f.wantsPlanes(ms));
    f.beginPlanes(ms);
    assert(!f.planes(stable,100*ms));
    assert(!f.planes(stable,1100*ms));
    // Two plausible storeys, a small surface or no classified ground cannot
    // provide an absolute floor. Missing evidence breaks the sequence.
    assert(!f.planes(Scan{{-1.148f,3,2},{-1.35f,1,2}},2100*ms));
    assert(!f.planes(Scan{{-1.148f,.3f,.3f}},3100*ms));
    assert(!f.planes(Scan{},4100*ms));
    assert(!f.planes(stable,5100*ms));
    assert(!f.planes(stable,6100*ms));
    assert(!f.planes(Scan{{-1.35f,3,2}},7100*ms));
    assert(!f.planes(stable,8100*ms));
    assert(!f.planes(stable,9100*ms));
    assert(!f.poll(world,9100*ms) && f.current.shift==0);
    const auto v=f.planes(stable,10100*ms);
    assert(v && v->reference==0 && std::abs(v->effective-.502f)<1e-5f);
    assert(v->local==-1.148f && std::abs(v->plane-.502f)<1e-5f);
    assert(!f.wantsPlanes(10200*ms));
    assert(!f.poll(world,10100*ms));
    assert(f.poll(world,10300*ms) && std::abs(f.current.shift+.502f)<1e-5f);
    // STAGE has a different height during a brief LOCAL_FLOOR dropout.
    // The correction must survive it even though the provider is closed.
    floorValid=false;
    stageY=-1.51f;
    assert(!f.poll(world,11300*ms));
    floorValid=true;
    assert(!f.poll(world,12300*ms) && !f.wantsPlanes(12300*ms));
    assert(std::abs(f.current.shift+.502f)<1e-5f);
    // The fallback can change or disappear without overriding an established
    // plane in the same LOCAL. No reapplication of the shift on focus changes.
    floorY=stageY=-1.170398f;
    assert(!f.poll(world,13300*ms) && !f.poll(world,13500*ms));
    f.refresh();
    floorValid=stageValid=false;
    assert(!f.poll(world,13600*ms) && !f.poll(world,16600*ms));
    assert(!f.wantsPlanes(16600*ms) && std::abs(f.current.shift+.502f)<1e-5f);
    floorValid=stageValid=true;
    // A new LOCAL cannot inherit a plane measured in the old frame.
    XrEventDataReferenceSpaceChangePending reset{};
    reset.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_LOCAL;
    reset.changeTime=17000*ms;
    assert(f.changed(reset) && !f.wantsPlanes(17000*ms));
    assert(!f.poll(world,17100*ms) && f.poll(world,17300*ms));
    assert(f.current.generation==2 && std::abs(f.current.shift+.479602f)<1e-5f);
    assert(f.wantsPlanes(17300*ms));
    f.beginPlanes(17300*ms);
    assert(!f.planes(Scan{},17500*ms) && !f.wantsPlanes(33000*ms));
    assert(!f.poll(world,33000*ms) && std::abs(f.current.shift+.479602f)<1e-5f);
    f.refresh();
    assert(f.wantsPlanes(34000*ms));
    f.close();

    FloorCheck bounded;
    bounded.begin(ms);
    assert(!bounded.sample(stable,ms));
    assert(!bounded.sample(stable,1001*ms));
    bounded.pause();
    assert(!bounded.sample(stable,2001*ms));
    assert(!bounded.sample(stable,3001*ms));
    assert(!bounded.sample(stable,16001*ms) && !bounded.pending(16001*ms));
    bounded.reset();
    bounded.begin(ms);
    assert(!bounded.sample(stable,ms) && !bounded.sample(stable,1001*ms));
    assert(bounded.sample(stable,2001*ms));
    assert(std::abs(bounded.worldY(-1.17f).value()-.022f)<1e-5f);
    assert(std::abs(bounded.worldY(-2.14f).value()-.992f)<1e-5f);
    assert(std::abs(bounded.worldY(-.65f).value()+.498f)<1e-5f);
    assert(std::abs(bounded.worldY(0.f).value()+1.148f)<1e-5f);
    assert(!bounded.worldY(100.f));

    // Replay after the user has set the system floor and restarted XR.
    Floor manual;
    world=raw;
    manual.init({},true);
    assert(manual.initial({},world,ms) && !manual.poll(world,ms));
    assert(manual.planeSpace(world)==raw);
    manual.beginPlanes(ms);
    assert(!manual.planes(stable,ms) && !manual.planes(stable,1001*ms));
    const auto same=manual.planes(stable,2001*ms);
    assert(same && std::abs(same->plane-.022398f)<1e-5f && same->effective==same->plane);
    assert(!manual.poll(world,2010*ms) && manual.poll(world,2210*ms));
    assert(std::abs(manual.current.shift+.022398f)<1e-5f);
    assert(!manual.poll(world,3210*ms) && !manual.wantsPlanes(3210*ms));
    // Losing permission returns to the unmodified system reference.
    manual.discardPlanes();
    assert(!manual.poll(world,3300*ms) && manual.poll(world,3500*ms));
    assert(manual.current.shift==0);
    manual.close();

    // No system floor at startup must not block the primary measurement.
    Floor onlyPlane;
    world=raw;
    floorValid=stageValid=false;
    onlyPlane.init({},true);
    assert(!onlyPlane.initial({},world,ms) && !onlyPlane.poll(world,ms));
    assert(onlyPlane.wantsPlanes(ms) && onlyPlane.planeSpace(world)==raw);
    onlyPlane.beginPlanes(ms);
    assert(!onlyPlane.planes(stable,ms) && !onlyPlane.planes(stable,1001*ms));
    assert(onlyPlane.planes(stable,2001*ms));
    assert(!onlyPlane.poll(world,2010*ms) && onlyPlane.poll(world,2210*ms));
    assert(onlyPlane.current.source==1 && std::abs(onlyPlane.current.shift-1.148f)<1e-5f);
    assert(!onlyPlane.poll(world,6000*ms) && onlyPlane.current.source==1);
    onlyPlane.close();
}

int main() {
    Floor f;
    f.init({},true);
    XrSpace world=raw;
    assert(f.initial({},world,ms) && world==shifted && origin==floorY && f.current.source==1);
    assert(!f.poll(world,ms));
    const int startupReads=reads;
    for (int t=2;t<900;++t) assert(!f.poll(world,t*ms));
    assert(reads==startupReads);
    // Do not sample an announced change before changeTime, or apply noise.
    XrEventDataReferenceSpaceChangePending change{};
    change.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_STAGE;
    change.changeTime=1200*ms;
    assert(!f.changed(change) && !f.poll(world,1250*ms) && reads==startupReads);
    floorY+=.001f;
    assert(!f.poll(world,1300*ms) && f.current.shift==0);
    f.refresh();
    floorY=origin-.10f;
    assert(!f.poll(world,1500*ms));
    floorY=origin-.05f;
    assert(!f.poll(world,1600*ms) && !f.poll(world,1700*ms));
    assert(f.poll(world,1800*ms) && std::abs(f.current.shift-.05f)<1e-5f);
    // An intermittent STAGE fallback must not jump to a different floor.
    floorValid=false;
    f.refresh();
    assert(!f.poll(world,2000*ms));
    floorValid=true;
    assert(!f.poll(world,2300*ms) && f.current.source==1);
    floorValid=false;
    f.refresh();
    for (int t=2400;t<3900;t+=100) assert(!f.poll(world,t*ms));
    assert(f.poll(world,3900*ms) && f.current.source==2 && std::abs(f.current.shift-.06f)<1e-5f);
    const auto last=f.current.shift;
    // Invalid, tilted and missing sources retain the last correction.
    floorValid=true;
    floorY=std::numeric_limits<float>::quiet_NaN();
    tilted=true;
    assert(!f.poll(world,5000*ms));
    stageValid=false;
    tilted=false;
    assert(f.poll(world,7600*ms) && f.current.source==0 && f.current.shift==last);
    assert(!f.poll(world,11000*ms));
    change.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_LOCAL;
    change.changeTime=12000*ms;
    assert(f.changed(change) && f.current.generation==2 && f.current.shift==last);
    floorY=origin;
    assert(!f.poll(world,12000*ms) && !f.poll(world,12100*ms));
    assert(f.poll(world,12300*ms) && f.current.source==1 && f.current.shift==0);
    f.close();
    assert(closes==3); // initial raw space, floor and stage. No XR world churn.
    Floor fallback;
    fallback.init({},false);
    world=raw;
    assert(!fallback.initial({},world,ms) && world==raw);
    stageValid=true;
    assert(!fallback.poll(world,ms) && fallback.poll(world,220*ms));
    assert(fallback.current.shift==-stageY && fallback.current.source==2);
    fallback.close();
    diagnostics();
    planeCheck();
}
