#pragma once

#include "fusion_input.h"
#include "controllers/profile.h"
#include "fusion_selection.h"
#include "correction.h"
#include "laser_focus.h"
#include "hand_input.h"
#include "psvrp_alignment.h"
#include "psvrp_fusion.h"

namespace psvrp::lighthouse {

// For extra axes SteamVR's "scroll" source can accept the binding
// but emits no events. Send the two compositor vector actions directly.
// Match the ordinary pointer at 90 Hz: 20 units/s for smooth scrolling,
// about 13 individual steps/s at full deflection. Leave the stick intact.
class DashboardScroll {
    struct Axis {
        pvr::InputComponent smooth,steps;
        float fraction=0;
        void update(float value) {
            if (!(std::abs(value)<=1.f)) value=0;
            smooth.set(value*(20.f/90.f));
            if (std::abs(value)<.1f || value*fraction<0) fraction=0;
            if (std::abs(value)>=.1f) fraction+=value;
            const float step=std::abs(fraction)>=7.f ? std::copysign(1.f,fraction) : 0.f;
            fraction-=step*7.f;
            steps.set(step);
        }
    } x,y;
public:
    void activate(PropertyContainerHandle_t c) {
        constexpr auto units=VRScalarUnits_NormalizedTwoSided;
        if (!x.smooth.axis(c,"/input/psvrp_smooth/x",units) || !y.smooth.axis(c,"/input/psvrp_smooth/y",units) ||
            !x.steps.axis(c,"/input/psvrp_steps/x",units) || !y.steps.axis(c,"/input/psvrp_steps/y",units))
            VRDriverLog()->Log("PSVRP fusion: Dashboard scroll unavailable");
    }
    void update(pvr::DeviceRoutes::Stick value={}) {
        x.update(value.x);
        y.update(value.y);
    }
    void deactivate() { update(); *this={}; }
};

// Keep a single property container and all its input handles even when the
// user starts with bare hands. Only the selected serial can attach.
class FusedController final : public ITrackedDeviceServerDriver {
    int side=0;
    IVRServerDriverHost* host=nullptr;
    IVRProperties* props=nullptr;
    IVRDriverLog* log=nullptr;
    alignment::Writer* observations=nullptr;
    alignment::Receiver* correction=nullptr;
    FusionInput* input=nullptr;
    controllers::Device selected;
    bool custom=false;
    pvr::DeviceRoutes routesOut;
    pvr::AppHand app;
    pvr::DashboardLaser laser;
    pvr::InputComponent primary;
    DashboardScroll scroll;
    bool releasing=false;
    std::atomic<uint32_t> id{k_unTrackedDeviceIndexInvalid};
    std::atomic<bool> rejected{};
    std::atomic<PropertyContainerHandle_t> container{};
    std::recursive_mutex lifecycle;
    ITrackedDeviceServerDriver* backend=nullptr;
    bool activated=false;

    // Backend callbacks, the headset's Present pulse and RunFrame can race.
    // Keep one pose publisher per side. A concurrent update replaces the
    // pending pose; a disconnect must always defeat an older tracked pose.
    std::recursive_mutex state;
    FusionSelection selection;
    DriverPose_t real{},palm=FusionSelection::palm(nullptr),current=palm;
    pvr::HandBones bones{};
    uint64_t realAt=0,palmAt=0,lastSample=0,openAt=0;
    uint64_t pin=0;
    bool openWithGaze=false;
    bool usingPhysical=false,publishing=false,pending=false;
    bool seenPose=false;
    int model=-1;

    void syncModel() {
        if (model==int(usingPhysical)) return;
        const auto& hand=selected.profile->sides[side];
        const char* name=usingPhysical ? hand.renderModel :
            custom ? hand.opticalModel : "{psvrp_pro}/rendermodels/psvrp_pro_hidden";
        if (!CVRPropertyHelpers(props).SetStringProperty(container,Prop_RenderModelName_String,name))
            model=int(usingPhysical);
    }
    void send(std::unique_lock<std::recursive_mutex>& lock) {
        pending=true;
        if (publishing) return;
        publishing=true;
        while (pending && id!=k_unTrackedDeviceIndexInvalid) {
            pending=false;
            auto slot=id.load();
            const auto pose=current;
            const auto publishingPin=pin;
            lock.unlock();
            host->TrackedDevicePoseUpdated(slot,pose,sizeof(pose));
            lock.lock();
            if (publishingPin && pin==publishingPin) correction->publishedPin(publishingPin);
        }
        publishing=false;
    }
    void refresh(std::unique_lock<std::recursive_mutex>& lock,uint64_t now,bool physicalFrame,
                 bool force=false,bool newHand=false,bool pinchEdge=false) {
        if (id==k_unTrackedDeviceIndexInvalid) return;
        // A backend may disappear without a final disconnected pose.
        // Do not let a cached pressed button pin the role indefinitely.
        if (real.deviceIsConnected && now>realAt+500) {
            real={};
            input->disconnect(side);
            observations->fusion(id,true,false,false);
        }
        auto physical=real;
        if (physical.deviceIsConnected && now>realAt+150) {
            physical.poseIsValid=false;
            physical.result=TrackingResult_Running_OutOfRange;
        }
        if (now>palmAt+150) palm=FusionSelection::palm(nullptr);
        const auto& hand=selected.profile->sides[side];
        // Keep normal pickup/release detection running underneath the
        // temporary source choice. Calibration is not a button or a grip.
        const bool tracked=physical.deviceIsConnected && physical.poseIsValid &&
                           physical.result==TrackingResult_Running_OK && now<=realAt+48;
        pin=correction->physicalPin(id,tracked);
        // Both sources share the same Lighthouse slot. Downstream hooks
        // transform either one. Compare in PICO space, submit physical as-is
        // and cancel only that downstream transform on the optical path.
        const auto outside=correction->external();
        const auto displayed=outside==alignment::identity ? physical :
            alignment::worldPose(physical,outside,alignment::rotation(outside));
        const bool next=selection.update(hand.grip,displayed,palm,force || input->pressed(side),now,pinchEdge) || pin;
        if (next && !selection.separating()) openAt=0;
        const bool change=next!=usingPhysical;
        if (change) {
            usingPhysical=next;
            if (custom) {
                routesOut.update(nullptr,nullptr);
                app.update();
                routesOut.blockStickUntilOpen();
                primary.set(false);
                scroll.update();
                laser.setTip(usingPhysical ? &hand.tip : nullptr);
            }
            input->select(side,usingPhysical);
            if (log) {
                char line[128];
                std::snprintf(line,sizeof(line),"PSVRP fusion %s: %s",side?"right":"left",
                              usingPhysical?selected.profile->label:"hand");
                log->Log(line);
            }
        }
        syncModel();
        const auto chosen=usingPhysical ? physical : palm;
        if (!change && physicalFrame!=usingPhysical && current.poseIsValid==chosen.poseIsValid) return;
        if (!usingPhysical && palm.poseIsValid && (newHand || change) && !input->optical(side,bones))
            palm=FusionSelection::palm(nullptr);
        current=usingPhysical ? physical : palm;
        if (!usingPhysical && current.poseIsValid && outside!=alignment::identity) {
            const auto undo=alignment::inverse(outside);
            current=alignment::worldPose(palm,undo,alignment::rotation(undo));
        }
        current.deviceIsConnected=true;
        send(lock);
    }

    EVRInitError activateReal() {
        if (!backend || activated || id==k_unTrackedDeviceIndexInvalid) return VRInitError_None;
        // Real Activate can synchronously publish properties, input and pose.
        const auto result=backend->Activate(id);
        activated=result==VRInitError_None;
        if (!activated) {
            if (log) log->Log("PSVRP fusion: physical controller activation failed");
            backend=nullptr;
            physical(DriverPose_t{});
        }
        return result;
    }

public:
    bool matches(const char* serial) const { return !_stricmp(serial,selected.serial); }
    bool configure(int which,const controllers::Device& device,IVRServerDriverHost* server,
                   IVRProperties* properties,IVRDriverLog* logger,alignment::Writer& raw,
                   alignment::Receiver& alignmentControl,FusionInput& controls,bool gestures,const routes::Snapshot* layout) {
        selected=device;
        side=which;
        rejected=false;
        host=server;
        props=properties;
        log=logger;
        observations=&raw;
        correction=&alignmentControl;
        input=&controls;
        custom=gestures;
        routesOut.configure(layout);
        return host->TrackedDeviceAdded(selected.serial,TrackedDeviceClass_Controller,this);
    }
    bool owns(uint32_t slot) const { return slot<k_unMaxTrackedDeviceCount && slot==id.load(); }
    bool ownsContainer(PropertyContainerHandle_t handle) const { return handle && handle==container.load(); }
    bool attach(ITrackedDeviceServerDriver* device) {
        std::lock_guard guard(lifecycle);
        if (!device || (backend && backend!=device && activated)) {
            if (log) log->Log("PSVRP fusion: duplicate live controller rejected");
            return false;
        }
        backend=device;
        return activateReal()==VRInitError_None;
    }
    void close() {
        std::lock_guard guard(lifecycle);
        // The provider has already joined its workers and can have freed
        // the original devices. Only release our own components here.
        activated=false;
        backend=nullptr;
        Deactivate();
        selected={};
    }
    EVRInitError Activate(uint32_t slot) override {
        std::lock_guard guard(lifecycle);
        if (id!=k_unTrackedDeviceIndexInvalid) return VRInitError_Driver_Failed;
        if (!slot || slot>=k_unMaxTrackedDeviceCount) {
            rejected=true;
            return VRInitError_Driver_Failed;
        }
        const auto c=props->TrackedDeviceToPropertyContainer(slot);
        if (!c) { rejected=true; return VRInitError_Driver_Failed; }
        CVRPropertyHelpers p(props);
        const auto& profile=*selected.profile;
        p.SetStringProperty(c,Prop_TrackingSystemName_String,"lighthouse");
        p.SetStringProperty(c,Prop_SerialNumber_String,selected.serial);
        p.SetStringProperty(c,Prop_ManufacturerName_String,profile.manufacturer);
        p.SetStringProperty(c,Prop_ModelNumber_String,profile.sides[side].modelNumber);
        p.SetStringProperty(c,Prop_ControllerType_String,profile.controllerType);
        char type[256]{};
        std::snprintf(type,sizeof(type),"%s%s",profile.registeredPrefix,selected.serial);
        p.SetStringProperty(c,Prop_RegisteredDeviceType_String,type);
        p.SetStringProperty(c,Prop_ResourceRoot_String,profile.resourceRoot);
        for (uint32_t i=0;i<profile.axes.size();++i)
            p.SetInt32Property(c,static_cast<ETrackedDeviceProperty>(Prop_Axis0Type_Int32+i),profile.axes[i]);
        p.SetInt32Property(c,Prop_ControllerRoleHint_Int32,side?TrackedControllerRole_RightHand:TrackedControllerRole_LeftHand);
        p.SetStringProperty(c,Prop_InputProfilePath_String,custom?"{psvrp_pro}/input/fusion_profile.json":profile.stockInput);
        if (!input->activate(side,c,slot,profile.inputs,profile.sides[side].grip)) {
            rejected=true;
            if (log) log->Log("PSVRP fusion: failed to create controller components");
            return VRInitError_Driver_Failed;
        }
        if (custom) {
            laser.activate(c,side,true);
            app.activate(c);
            if (!primary.button(c,"/input/psvrp_primary/click"))
                VRDriverLog()->Log("PSVRP fusion: Dashboard trigger unavailable");
            scroll.activate(c);
            routesOut.activate(c,side?routes::Right:routes::Left);
        }
        container=c;
        syncModel();
        observations->fusion(slot,true,false,false);
        id=slot;
        rejected=false;
        activateReal();
        return VRInitError_None;
    }
    void Deactivate() override {
        std::lock_guard guard(lifecycle);
        if (activated) { activated=false; backend->Deactivate(); }
        std::lock_guard lock(state);
        const auto slot=id.exchange(k_unTrackedDeviceIndexInvalid);
        if (slot==k_unTrackedDeviceIndexInvalid) return;
        correction->physicalPin(slot,false);
        pin=0;
        observations->fusion(slot,false,false,false);
        if (custom) {
            routesOut.deactivate();
            app.deactivate();
            primary.set(false);
            primary={};
            releasing=false;
            scroll.deactivate();
            laser.deactivate();
        }
        input->deactivate(side);
        container=0;
        real={}; palm=current=FusionSelection::palm(nullptr);
        selection={};
        realAt=palmAt=lastSample=openAt=0;
        model=-1;
        seenPose=usingPhysical=pending=false;
    }
    void EnterStandby() override {
        std::lock_guard guard(lifecycle);
        if (activated) backend->EnterStandby();
    }
    void* GetComponent(const char* name) override {
        std::lock_guard guard(lifecycle);
        return activated?backend->GetComponent(name):nullptr;
    }
    void DebugRequest(const char* cmd,char* reply,uint32_t size) override {
        std::lock_guard guard(lifecycle);
        if (activated) backend->DebugRequest(cmd,reply,size);
        else if (reply && size) *reply=0;
    }
    DriverPose_t GetPose() override {
        std::lock_guard lock(state);
        return current;
    }
    void physical(const DriverPose_t& pose) {
        std::unique_lock lock(state);
        if (id==k_unTrackedDeviceIndexInvalid) return;
        const bool before=real.deviceIsConnected;
        real=pose;
        seenPose=true;
        realAt=GetTickCount64();
        if (!real.deviceIsConnected) {
            input->disconnect(side);
        }
        const bool wasPhysical=usingPhysical;
        refresh(lock,realAt,true);
        if (before!=real.deviceIsConnected || wasPhysical!=usingPhysical)
            observations->fusion(id,true,real.deviceIsConnected,usingPhysical);
    }
    void press() {
        std::unique_lock lock(state);
        if (id==k_unTrackedDeviceIndexInvalid) return;
        // Some backends issue the first button event before the first pose.
        if (!seenPose) {
            real=FusionSelection::palm(nullptr);
            realAt=GetTickCount64();
        } else if (!real.deviceIsConnected) {
            input->disconnect(side);
            return;
        }
        refresh(lock,GetTickCount64(),true,true);
        observations->fusion(id,true,real.deviceIsConnected,usingPhysical);
    }
    unsigned pulse(const hands::Snapshot* frame,const routes::Snapshot* sample,uint64_t now,int visibility,
                   LaserSource& source) {
        std::unique_lock lock(state);
        if (id==k_unTrackedDeviceIndexInvalid)
            return rejected ? psvrp::fusion::Fallback : psvrp::fusion::Pending;
        if (visibility>=0 && custom) laser.visibilityChanged(visibility!=0);
        const auto* hand=frame?&frame->hands[side]:nullptr;
        const bool fresh=hand && frame->pose_id!=lastSample;
        releasing=false;
        if (!hand || fresh) {
            const auto next=FusionSelection::palm(hand && pvr::handSkeleton(*hand,!side,bones)?hand:nullptr);
            // On loss, release on the last valid target before invalidating
            // the pose. Otherwise SteamVR synthesizes a mouse-up at (0,0).
            if (custom && !usingPhysical && !next.poseIsValid && laser.clicking()) {
                releasing=true;
                return psvrp::fusion::Untracked;
            }
            palm=next;
            lastSample=frame?frame->pose_id:0;
            palmAt=frame?frame->tick_ms:0;
        }
        const bool wasPhysical=usingPhysical;
        // During release, remember an actual neutral sample. A closed hand
        // returning from occlusion must never become a synthetic pinch.
        const bool valid=custom && hand && sample && palm.poseIsValid;
        const auto request=valid ? sample->capture(side?routes::Right:routes::Left) : 0u;
        bool fingerDown=false;
        if (valid) for (uint32_t i=0;i<sample->count;++i) {
            const auto& s=sample->slots[i];
            if (s.device==(side?routes::Right:routes::Left) &&
                (s.kind==routes::PinchStick || s.kind==routes::PinchTrigger) && s.pressed()) fingerDown=true;
        }
        const bool pinchEdge=openAt && now>=openAt && now-openAt<=95 &&
                             (fingerDown || request==routes::Index || request==routes::Lock);
        refresh(lock,now,false,false,fresh,pinchEdge);
        if (!usingPhysical && pinchEdge) {
            routesOut.blockStickUntilOpen(false);
            source.handoff=openWithGaze;
        }
        if (usingPhysical && selection.separating() && valid && !request && !fingerDown) {
            openAt=now;
            openWithGaze=Dashboard::usable(*frame,side);
        } else openAt=0;
        if (wasPhysical!=usingPhysical) observations->fusion(id,true,real.deviceIsConnected,usingPhysical);
        if (id==k_unTrackedDeviceIndexInvalid) return psvrp::fusion::Pending;
        const auto trigger=input->trigger(side);
        source.trigger=trigger.down;
        source.press=trigger.sequence;
        if (usingPhysical) {
            source.held=selection.held();
            source.tip=source.held && current.poseIsValid;
            return current.poseIsValid ? psvrp::fusion::Physical : psvrp::fusion::ButtonsOnly;
        }
        const auto status=current.poseIsValid ? psvrp::fusion::Optical : psvrp::fusion::Untracked;
        if (custom && hand && palm.poseIsValid && sample) source.optical(*frame,*sample,side);
        return status;
    }
    bool dashboard(const hands::Snapshot* frame,const routes::Snapshot* sample,uint64_t now,
                   const psvrp::fusion::LaserControl& control) {
        std::lock_guard lock(state);
        if (!custom || id==k_unTrackedDeviceIndexInvalid) return false;
        if (usingPhysical) {
            auto command=control;
            app.update(false,selection.held() && current.poseIsValid);
            if (!selection.held() || !current.poseIsValid) command={true};
            primary.set(laser.physicalUpdate(command,now));
            return false;
        }
        const bool matched=!releasing && frame && palm.poseIsValid && sample &&
                           lastSample==frame->pose_id && sample->pose_id==lastSample;
        app.update(!releasing && current.poseIsValid,false,matched ? sample->pinches[side] : 0);
        if (sample && !matched) routesOut.blockStickUntilOpen();
        const auto* optical=matched?frame:nullptr;
        const auto pointer=laser.update(optical,sample,now,control);
        const auto stick=routesOut.update(matched?sample:nullptr,matched?&frame->hands[side].joints[0]:nullptr,
                                          pointer,control.managed,control.menu);
        // Game actions use only the gesture sources bound by SteamVR.
        scroll.update(control.menu ? stick : pvr::DeviceRoutes::Stick{});
        if (!releasing) laser.releaseIfIdle(pointer.valid);
        return laser.pinching() || pointer.locked;
    }
};

} // namespace psvrp::lighthouse
