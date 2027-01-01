#pragma once

#include <openvr_driver.h>
#include "psvrp_alignment.h"
#include "correction.h"
#include "origin.h"
#include "fusion.h"
#include <array>
#include <atomic>
#include <cstdio>
#include <cstring>
#include <utility>

namespace psvrp::lighthouse {
using namespace vr;

template<typename T>
T* query(IVRDriverContext* context,const char* version) {
    EVRInitError error=VRInitError_None;
    return static_cast<T*>(context->GetGenericInterface(version,&error));
}

// In transparent mode only the host is replaced. In fusion sessions route
// the matching Index through the persistent device and its input handles.
class Bridge final : public IVRDriverContext, public IVRServerDriverHost {
    IVRDriverContext* context=nullptr;
    IVRServerDriverHost* host=nullptr;
    IVRDriverLog* log=nullptr;
    IServerTrackedDeviceProvider* provider=nullptr;
    std::array<std::atomic_flag,k_unMaxTrackedDeviceCount> seen{};
    std::atomic_flag firstHaptic{};
    psvrp::alignment::Writer alignment;
    psvrp::alignment::Receiver correction;
    Origin origin;
    Fusion fusion;

    // OpenHouse may send a reference just once, before the agent can
    // identify its slot. Save only upstream callbacks from this backend.
    // The synthetic origin calls the real host directly and never enters here.
    struct Slot {
        SRWLOCK lock=SRWLOCK_INIT;
        DriverPose_t raw{};
        unsigned live=0;
        bool valid=false,refresh=false,replaying=false,pending=false;
    } slots[k_unMaxTrackedDeviceCount];

    void forward(uint32_t id,const DriverPose_t& pose,uint32_t size) {
        DriverPose_t transformed;
        const bool changed=correction.corrected(id,pose,size,transformed);
        const auto& output=changed?transformed:pose;
        if (!fusion.forward(id,output,size)) host->TrackedDevicePoseUpdated(id,output,size);
    }
    // Enter with the slot locked, leave unlocked. Don't call SteamVR under
    // a lock. A concurrent or reentrant update during a replay must be the
    // last pose delivered, including a disconnect or loss of tracking.
    void flush(uint32_t id,Slot& slot) {
        if (!slot.live && !slot.replaying && slot.refresh) {
            slot.refresh=false;
            if (slot.valid) {
                slot.replaying=true;
                do {
                    slot.pending=slot.refresh=false;
                    const auto raw=slot.raw;
                    ReleaseSRWLockExclusive(&slot.lock);
                    forward(id,raw,sizeof(raw));
                    AcquireSRWLockExclusive(&slot.lock);
                } while (slot.pending || (slot.refresh && slot.valid));
                slot.replaying=false;
            }
        }
        ReleaseSRWLockExclusive(&slot.lock);
    }
    void upstream(uint32_t id,const DriverPose_t& pose,uint32_t size) {
        if (!correction.enabled() || !id || id>=k_unMaxTrackedDeviceCount) {
            alignment.publish(id,pose,size);
            if (!fusion.forward(id,pose,size)) host->TrackedDevicePoseUpdated(id,pose,size);
            return;
        }
        auto& slot=slots[id];
        AcquireSRWLockExclusive(&slot.lock);
        alignment.publish(id,pose,size);
        slot.valid=size==sizeof(pose) && pose.deviceIsConnected && pose.poseIsValid &&
                   pose.result==TrackingResult_Running_OK;
        if (size==sizeof(pose)) slot.raw=pose;
        if (slot.valid) correction.observe(id,pose);
        if (slot.replaying && size==sizeof(pose)) {
            slot.pending=true;
            ReleaseSRWLockExclusive(&slot.lock);
            return;
        }
        slot.pending=false;
        ++slot.live;
        ReleaseSRWLockExclusive(&slot.lock);
        forward(id,pose,size);
        AcquireSRWLockExclusive(&slot.lock);
        --slot.live;
        flush(id,slot);
    }
public:
    unsigned buttonState() const { return fusion.buttonState(); }
    unsigned pulse(const hands::Snapshot* frame,const routes::Snapshot* sample,uint64_t now,int visibility) {
        return fusion.pulse(frame,sample,now,visibility);
    }
    EVRInitError init(IVRDriverContext* real,IServerTrackedDeviceProvider* backend,
                      const wchar_t* routeMapping=routes::name) {
        if (!real || !backend || provider) return VRInitError_Driver_Failed;
        context=real;
        host=query<IVRServerDriverHost>(real,IVRServerDriverHost_Version);
        if (!host) return VRInitError_Init_InterfaceNotFound;
        log=query<IVRDriverLog>(real,IVRDriverLog_Version);
        for (auto& flag:seen) flag.clear();
        for (auto& slot:slots) slot.valid=slot.refresh=false;
        firstHaptic.clear();
        if (alignment.open(false)) {
            correction.open();
            origin.configure(real);
        }
        fusion.open(real,host,log,alignment,correction,routeMapping);
        const auto result=backend->Init(this);
        if (result==VRInitError_None) provider=backend;
        else { fusion.close(); origin.close(); correction.close(); alignment.close(); }
        return result;
    }
    const char* const* GetInterfaceVersions() {
        return provider ? provider->GetInterfaceVersions() : k_InterfaceVersions;
    }
    void RunFrame() {
        if (provider) {
            // A static reference may never report again. Inspect its latest
            // genuine observation before acknowledging the command.
            auto changed=correction.poll(GetTickCount64(),[this](uint32_t id,auto accept) {
                auto& slot=slots[id];
                AcquireSRWLockExclusive(&slot.lock);
                accept(slot.valid ? &slot.raw : nullptr);
                ReleaseSRWLockExclusive(&slot.lock);
            });
            while (changed) {
                const auto id=static_cast<uint32_t>(std::countr_zero(changed));
                changed&=changed-1;
                auto& slot=slots[id];
                AcquireSRWLockExclusive(&slot.lock);
                slot.refresh=true;
                flush(id,slot);
            }
            correction.replayComplete();
            provider->RunFrame();
            origin.poll(host,log);
        }
    }
    bool ShouldBlockStandbyMode() { return provider && provider->ShouldBlockStandbyMode(); }
    void EnterStandby() { if (provider) provider->EnterStandby(); }
    void LeaveStandby() { if (provider) provider->LeaveStandby(); }
    void Cleanup() {
        // Cleanup joins the backend's threads. They may still call the host.
        if (auto* old=std::exchange(provider,nullptr)) {
            old->Cleanup();
            fusion.close();
        }
        origin.close();
        correction.close();
        alignment.close();
    }

    DriverHandle_t GetDriverHandle() override { return context->GetDriverHandle(); }
    void* GetGenericInterface(const char* version,EVRInitError* error=nullptr) override {
        if (version && !std::strcmp(version,IVRServerDriverHost_Version)) {
            if (error) *error=VRInitError_None;
            return static_cast<IVRServerDriverHost*>(this);
        }
        return fusion.interfaceFor(version,context->GetGenericInterface(version,error));
    }

    bool TrackedDeviceAdded(const char* serial,ETrackedDeviceClass cls,ITrackedDeviceServerDriver* device) override {
        if (auto* hand=fusion.find(serial,cls)) {
            const bool ok=hand->attach(device);
            if (ok) fusion.accepted(serial,cls);
            return ok;
        }
        // SteamVR may synchronously call Activate. Hold no locks here.
        const bool ok=host->TrackedDeviceAdded(serial,cls,device);
        if (ok) fusion.accepted(serial,cls);
        if (log) {
            char line[160];
            std::snprintf(line,sizeof(line),"PSVRP proxy: device %.80s class=%d accepted=%d",
                serial ? serial : "?",int(cls),int(ok));
            log->Log(line);
        }
        return ok;
    }
    void TrackedDevicePoseUpdated(uint32_t id,const DriverPose_t& pose,uint32_t size) override {
        upstream(id,pose,size);
        if (log && id<seen.size() && size==sizeof(pose) && pose.poseIsValid && pose.deviceIsConnected &&
            !seen[id].test(std::memory_order_relaxed) && !seen[id].test_and_set(std::memory_order_relaxed)) {
            char line[80];
            std::snprintf(line,sizeof(line),"PSVRP proxy: first valid pose id=%u",id);
            log->Log(line);
        }
    }
    bool PollNextEvent(VREvent_t* event,uint32_t size) override {
        // Never drain events on our own. Consume only suppressed haptics
        // for a fused hand currently driven by the optical source.
        bool ok;
        do { ok=host->PollNextEvent(event,size); }
        while (ok && event && size==sizeof(*event) && !fusion.allow(*event));
        if (ok && log && event && size==sizeof(*event) && event->eventType==VREvent_Input_HapticVibration &&
            !firstHaptic.test_and_set(std::memory_order_relaxed))
            log->Log("PSVRP proxy: first haptic forwarded");
        return ok;
    }
    bool IsExiting() override { return host->IsExiting(); }
    void VsyncEvent(double offset) override { host->VsyncEvent(offset); }
    void VendorSpecificEvent(uint32_t id,EVREventType type,const VREvent_Data_t& data,double offset) override {
        host->VendorSpecificEvent(id,type,data,offset);
    }
    void GetRawTrackedDevicePoses(float time,TrackedDevicePose_t* out,uint32_t count) override {
        host->GetRawTrackedDevicePoses(time,out,count);
    }
    void RequestRestart(const char* reason,const char* exe,const char* args,const char* cwd) override {
        host->RequestRestart(reason,exe,args,cwd);
    }
    uint32_t GetFrameTimings(Compositor_FrameTiming* timing,uint32_t count) override {
        return host->GetFrameTimings(timing,count);
    }
    void SetDisplayEyeToHead(uint32_t id,const HmdMatrix34_t& left,const HmdMatrix34_t& right) override {
        host->SetDisplayEyeToHead(id,left,right);
    }
    void SetDisplayProjectionRaw(uint32_t id,const HmdRect2_t& left,const HmdRect2_t& right) override {
        host->SetDisplayProjectionRaw(id,left,right);
    }
    void SetRecommendedRenderTargetSize(uint32_t id,uint32_t width,uint32_t height) override {
        host->SetRecommendedRenderTargetSize(id,width,height);
    }
};
} // namespace psvrp::lighthouse
