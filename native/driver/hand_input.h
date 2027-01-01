#pragma once

#include "route_input.h"
#include "hand_skeleton.h"
#include "psvrp_fusion.h"
#include "controllers/profile.h"
#include "beam.h"
#include <mutex>

namespace pvr {
using namespace vr;

// A headset can still carry ordinary routed components. Its eye tracking
// component belongs to the HMD and is independent of the Dashboard pointer.
class HeadsetRoutes {
    DeviceRoutes routes;
    InputComponent keys[4],turn,zero;
public:
    void configure(const psvrp::routes::Snapshot* layout) { routes.configure(layout); }
    void activate(PropertyContainerHandle_t props) {
        auto* v=VRProperties();
        v->SetStringProperty(props,Prop_ControllerType_String,"psvrp_pro_hmd");
        v->SetStringProperty(props,Prop_InputProfilePath_String,"{psvrp_pro}/input/hmd_profile.json");
        routes.activate(props,psvrp::routes::Hmd);
        if (!VRDriverInput()) return;
        constexpr const char* paths[]={"/input/psvrp_ai/click","/input/psvrp_crown/click",
            "/input/psvrp_volume_up/click","/input/psvrp_volume_down/click"};
        for (int i=0;i<4;++i) if (!keys[i].button(props,paths[i]))
            VRDriverLog()->Log("psvrp_pro: headset button unavailable");
        if (!turn.axis(props,"/input/psvrp_turn/x",VRScalarUnits_NormalizedTwoSided) ||
            !zero.axis(props,"/input/psvrp_turn/y",VRScalarUnits_NormalizedTwoSided))
            VRDriverLog()->Log("psvrp_pro: crown rotation unavailable");
    }
    void buttons(uint32_t word) {
        for (int i=0;i<4;++i) keys[i].set((word&(1u<<i))!=0);
        const auto delta=static_cast<int8_t>(word>>8);
        turn.set(float(delta)/127.f);
    }
    void update(const psvrp::hands::Snapshot* frame,const psvrp::routes::Snapshot* sample) {
        const bool tracked=frame && sample && frame->pose_id==sample->pose_id &&
                           (frame->flags&psvrp::hands::head_valid);
        psvrp::hands::Joint head{};
        if (tracked) {
            const auto& p=frame->position;
            const auto& q=frame->rotation;
            head={p[0],p[1],p[2],q[0],q[1],q[2],q[3]};
        }
        routes.update(sample,tracked ? &head : nullptr);
    }
    void deactivate() {
        buttons(0);
        for (auto& key:keys) key={};
        turn=zero={};
        routes.deactivate();
    }
};

// Independent application actions. Dashboard arbitration may suppress a
// click or move it to another side; applications still see the Wasm edges.
struct AppHand {
    InputComponent optical,held,index,middle;
    void activate(PropertyContainerHandle_t props) {
        auto create=[&](InputComponent& c,const char* name) {
            if (!c.button(props,name)) VRDriverLog()->Log("psvrp_pro: hand action unavailable");
        };
        create(optical,"/input/psvrp_optical/click");
        create(held,"/input/psvrp_held/click");
        create(index,"/input/psvrp_index_pinch/click");
        create(middle,"/input/psvrp_middle_pinch/click");
    }
    void update(bool tracked=false,bool grip=false,uint32_t gestures=0) {
        if (!tracked) {
            index.set(false);
            middle.set(false);
            optical.set(false);
            held.set(grip);
        } else {
            held.set(false);
            optical.set(true);
            index.set((gestures&psvrp::routes::Index)!=0);
            middle.set((gestures&psvrp::routes::Lock)!=0);
        }
    }
    void deactivate() { update(); *this={}; }
};

// SteamVR treats the laser pose as an offset from its controller.
// Compose inverse(palm) * head * gaze using one PHN1 snapshot. The palm,
// skeleton and /eyetracking remain the original tracking measurements.
class DashboardLaser {
    VRInputComponentHandle_t pose{};
    PropertyContainerHandle_t container{};
    HmdMatrix34_t physicalTip{};
    bool lit=false;
    void beam(bool show) {
        if (!container || lit==show) return;
        auto offset=show ? physicalTip : HmdMatrix34_t{};
        if (!VRProperties()->SetProperty(container,psvrp::beam::tip,&offset,sizeof(offset),k_unHmdMatrix34PropertyTag))
            lit=show;
    }
    InputComponent claim;
    psvrp::Dashboard dashboard;
    bool pointing=false;
    int side=1;
    // A quick tap may finish before the compositor has changed hands.
    // Preserve one short down/up pair, only while the same ray stays valid.
    bool pending=false,sent=false;
    uint64_t releaseAt=0;
    void cancel() { pending=sent=false; releaseAt=0; }
    bool click(bool pressed,const psvrp::fusion::LaserControl& control,uint64_t now) {
        if (!control.managed) return pressed;
        if (!control.owner) { cancel(); return false; }
        if (control.settling) { pending|=pressed; return false; }
        if (pending && !sent) releaseAt=now+22;
        sent=pressed || pending || now<releaseAt;
        pending=false;
        return sent;
    }

    bool point(const psvrp::hands::Snapshot& frame,const psvrp::DashboardInput& input) {
        const auto& p=frame.position;
        const auto& q=frame.rotation;
        const float head[]={p[0],p[1],p[2],q[0],q[1],q[2],q[3]};
        const auto relative=componentOffset(head,&frame.hands[side].joints[0]);
        float x=input.x,y=input.y,z=input.z;
        const float n=std::sqrt(x*x+y*y+z*z);
        if (!(n>.9f && n<1.1f && z<-.15f)) return false;
        x/=n; y/=n; z/=n;
        const float h=std::sqrt(x*x+z*z);
        // Use the same roll convention as the head-local ray: -Z points
        // at the target, +X lies in the head's horizontal plane.
        const float gaze[3][3]={{-z/h,-x*y/h,-x},{0,h,-y},{x/h,-z*y/h,-z}};
        auto m=relative;
        for (int i=0;i<3;++i) {
            const auto& r=relative.m[i];
            for (int j=0;j<3;++j)
                m.m[i][j]=r[0]*gaze[0][j]+r[1]*gaze[1][j]+r[2]*gaze[2][j];
        }
        return !VRDriverInput()->UpdatePoseComponent(pose,&m,0);
    }
    bool center() {
        constexpr HmdMatrix34_t identity={{{1,0,0,0},{0,1,0,0},{0,0,1,0}}};
        return !VRDriverInput()->UpdatePoseComponent(pose,&identity,0);
    }
public:
    void activate(PropertyContainerHandle_t props,int which=1,bool fused=false) {
        side=which;
        if (fused) {
            container=props;
            lit=true;
            beam(false);
        }
        if (VRDriverInput()->CreatePoseComponent(props,"/pose/psvrp_gaze",&pose) || !pose ||
            !claim.button(props,"/input/psvrp_claim/click") || !center()) {
            pose=0;
            claim={};
            VRDriverLog()->Log(side?"psvrp_pro: right Dashboard laser unavailable":"psvrp_pro: left Dashboard laser unavailable");
        } else VRDriverLog()->Log(side?"psvrp_pro: right Dashboard laser ready":"psvrp_pro: left Dashboard laser ready");
    }
    void visibilityChanged(bool shown) { dashboard.visibilityChanged(shown); }
    bool clicking() const { return dashboard.clicking() || sent; }
    bool pinching() const { return dashboard.clicking(); }
    bool physicalUpdate(const psvrp::fusion::LaserControl& control,uint64_t now) {
        beam(control.owner);
        claim.set(control.claim);
        return click(control.trigger,control,now);
    }
    // Only change the local laser component. Never change /pose/raw.
    void setTip(const psvrp::controllers::Tip* offset) {
        beam(false);
        physicalTip={};
        if (!pose) return;
        cancel();
        claim.set(false);
        dashboard.update(nullptr,0,0);
        pointing=false;
        if (!offset) { center(); return; }
        using namespace DirectX;
        auto tip=XMMatrixRotationX(XMConvertToRadians(offset->pitch))*
                 XMMatrixRotationY(XMConvertToRadians(offset->yaw))*
                 XMMatrixRotationZ(XMConvertToRadians(offset->roll));
        tip.r[3]=XMVectorSet(offset->x,offset->y,offset->z,1);
        XMFLOAT3X4 value;
        XMStoreFloat3x4(&value,tip);
        const auto transform=std::bit_cast<HmdMatrix34_t>(value);
        if (!VRDriverInput()->UpdatePoseComponent(pose,&transform,0)) physicalTip=transform;
    }
    psvrp::DashboardInput update(const psvrp::hands::Snapshot* frame,
                                 const psvrp::routes::Snapshot* sample,uint64_t now,
                                 psvrp::fusion::LaserControl control={}) {
        if (!pose) return {};
        const auto request=control.managed ? control.capture :
            sample ? sample->capture(side?psvrp::routes::Right:psvrp::routes::Left) : 0;
        auto input=dashboard.update(frame,now,request,side,control.handoff);
        if (input.valid && point(*frame,input)) {
            pointing=true;
            claim.set(control.managed ? control.claim : input.claim);
            input.click=click(input.click,control,now);
            return input;
        }
        if (input.valid) dashboard.update(nullptr,now,0);
        claim.set(false);
        cancel();
        return {};
    }
    // Release captured buttons before changing an invalid ray's offset.
    void releaseIfIdle(bool valid) {
        if (!valid && pointing && center()) pointing=false;
    }
    void deactivate() {
        beam(false);
        claim.set(false);
        releaseIfIdle(false);
        *this={};
    }
};

class HandController final : public ITrackedDeviceServerDriver {
    const bool left;
    std::mutex lock;
    uint32_t index=k_unTrackedDeviceIndexInvalid;
    VRInputComponentHandle_t skeleton{};
    DeviceRoutes routes;
    DashboardLaser laser;
    AppHand app;
    DriverPose_t current{};
    uint64_t lastId{};
    bool reported{};

    bool publishBones(const psvrp::hands::Hand& hand) {
        HandBones bones;
        if (!skeleton || !handSkeleton(hand,left,bones)) return false;
        auto* in=VRDriverInput();
        const bool success=!in->UpdateSkeletonComponent(skeleton,VRSkeletalMotionRange_WithController,bones,31) &&
                           !in->UpdateSkeletonComponent(skeleton,VRSkeletalMotionRange_WithoutController,bones,31);
        if (!reported) {
            VRDriverLog()->Log(success ? (left ? "psvrp_pro: left skeleton accepted (31 bones)" :
                                                 "psvrp_pro: right skeleton accepted (31 bones)") :
                                          "psvrp_pro: hand skeleton rejected");
            reported=true;
        }
        return success;
    }
public:
    explicit HandController(bool isLeft):left(isLeft) {}
    void configure(const psvrp::routes::Snapshot* layout) { routes.configure(layout); }
    void visibilityChanged(bool shown) {
        std::lock_guard guard(lock);
        laser.visibilityChanged(shown);
    }
    EVRInitError Activate(uint32_t id) override {
        std::lock_guard guard(lock);
        auto* in=VRDriverInput();
        if (!in) return VRInitError_Init_InterfaceNotFound;
        auto* v=VRProperties();
        const auto props=v->TrackedDeviceToPropertyContainer(id);
        v->SetStringProperty(props,Prop_ManufacturerName_String,"PSVRP");
        v->SetStringProperty(props,Prop_ModelNumber_String,left?"PSVRP Pro Left Hand":"PSVRP Pro Right Hand");
        v->SetStringProperty(props,Prop_RenderModelName_String,"{psvrp_pro}/rendermodels/psvrp_pro_hidden");
        v->SetStringProperty(props,Prop_ControllerType_String,left?"psvrp_pro_left":"psvrp_pro_right");
        v->SetInt32Property(props,Prop_ControllerRoleHint_Int32,left?TrackedControllerRole_LeftHand:TrackedControllerRole_RightHand);
        v->SetInt32Property(props,Prop_ControllerHandSelectionPriority_Int32,-1);
        v->SetStringProperty(props,Prop_InputProfilePath_String,left?"{psvrp_pro}/input/left_profile.json":
                                                                     "{psvrp_pro}/input/right_profile.json");
        if (in->CreateSkeletonComponent(props,left?"/input/skeleton/left":"/input/skeleton/right",
                left?"/skeleton/hand/left":"/skeleton/hand/right","/pose/raw",VRSkeletalTracking_Full,
                nullptr,0,&skeleton) || !skeleton)
            VRDriverLog()->Log("psvrp_pro: hand skeleton component unavailable");
        laser.activate(props,left?0:1);
        app.activate(props);
        routes.activate(props,left ? psvrp::routes::Left : psvrp::routes::Right);
        index=id;
        VRDriverLog()->Log(left?"psvrp_pro: left hand activated":"psvrp_pro: right hand activated");
        return VRInitError_None;
    }
    void Deactivate() override {
        std::lock_guard guard(lock);
        routes.deactivate();
        laser.deactivate();
        app.deactivate();
        skeleton=0;
        index=k_unTrackedDeviceIndexInvalid;
        current={};
        lastId=0;
        reported=false;
    }
    void EnterStandby() override {}
    void* GetComponent(const char*) override { return nullptr; }
    void DebugRequest(const char*,char* out,uint32_t size) override { if (out && size) *out=0; }
    DriverPose_t GetPose() override { std::lock_guard guard(lock); return current; }

    bool update(const psvrp::hands::Snapshot* frame,const psvrp::routes::Snapshot* sample,uint64_t now,
                psvrp::fusion::LaserControl control={}) {
        std::unique_lock guard(lock);
        if (index==k_unTrackedDeviceIndexInvalid) return false;
        const auto id=frame ? frame->pose_id : 0;
        const bool repeat=current.deviceIsConnected && id==lastId;
        const auto* hand=frame ? &frame->hands[left?0:1] : nullptr;
        // On explicit hand loss SteamVR otherwise synthesizes MouseUp at
        // (0,0). Release at the last aim this pulse, then invalidate the palm
        // on the next one. Never publish a fabricated pose or hold the click.
        if (hand && !hand->valid && laser.clicking()) {
            app.update();
            laser.update(nullptr,nullptr,now);
            routes.update(sample,nullptr);
            return false;
        }
        const bool active=hand && (repeat ? current.poseIsValid : publishBones(*hand));
        // /pose/raw uses the unmodified palm. Wrist/finger basis corrections
        // in handSkeleton do not apply to this device transform.
        const auto* palm=active ? &hand->joints[0] : nullptr;
        const bool matched=palm && sample && sample->pose_id==id;
        app.update(active,false,matched ? sample->pinches[left?0:1] : 0);
        if (!repeat && (active || !current.deviceIsConnected || current.poseIsValid)) {
            DriverPose_t pose{};
            pose.qWorldFromDriverRotation.w=pose.qDriverFromHeadRotation.w=pose.qRotation.w=1;
            // Keep both roles stable through occlusion. Never present a stale
            // skeleton as a tracked palm after losing one of the 26 joints.
            pose.deviceIsConnected=true;
            pose.poseIsValid=active;
            pose.result=active?TrackingResult_Running_OK:TrackingResult_Running_OutOfRange;
            if (active) {
                const auto& p=*palm;
                pose.vecPosition[0]=p.x;
                pose.vecPosition[1]=p.y;
                pose.vecPosition[2]=p.z;
                const auto scale=1./std::sqrt(p.qx*p.qx+p.qy*p.qy+p.qz*p.qz+p.qw*p.qw);
                pose.qRotation={p.qw*scale,p.qx*scale,p.qy*scale,p.qz*scale};
            }
            current=pose;
            lastId=id;
            const auto device=index;
            // Publish the raw transform before the local laser offset. Neither
            // takes the other frame's transform, even across reactivation.
            guard.unlock();
            VRServerDriverHost()->TrackedDevicePoseUpdated(device,pose,sizeof(pose));
            guard.lock();
            if (index!=device || lastId!=id) return false;
        }
        const auto input=laser.update(matched ? frame : nullptr,sample,now,control);
        routes.update(sample,matched ? palm : nullptr,input,control.managed,control.menu);
        laser.releaseIfIdle(input.valid);
        return laser.pinching() || input.locked;
    }
};
} // namespace pvr
