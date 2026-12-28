#pragma once

#include <openvr_driver.h>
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

// Only substitute the exact host ABI we implement. Keep the original device,
// input, property and event identities. In particular OpenHouse can request
// both IVRDriverInput_004 and _005, which are not interchangeable.
class Bridge final : public IVRDriverContext, public IVRServerDriverHost {
    IVRDriverContext* context=nullptr;
    IVRServerDriverHost* host=nullptr;
    IVRDriverLog* log=nullptr;
    IServerTrackedDeviceProvider* provider=nullptr;
    std::array<std::atomic_flag,k_unMaxTrackedDeviceCount> seen{};
    std::atomic_flag firstHaptic{};
public:
    EVRInitError init(IVRDriverContext* real,IServerTrackedDeviceProvider* backend) {
        if (!real || !backend || provider) return VRInitError_Driver_Failed;
        context=real;
        host=query<IVRServerDriverHost>(real,IVRServerDriverHost_Version);
        if (!host) return VRInitError_Init_InterfaceNotFound;
        log=query<IVRDriverLog>(real,IVRDriverLog_Version);
        for (auto& flag:seen) flag.clear();
        firstHaptic.clear();
        const auto result=backend->Init(this);
        if (result==VRInitError_None) provider=backend;
        return result;
    }
    const char* const* GetInterfaceVersions() {
        return provider ? provider->GetInterfaceVersions() : k_InterfaceVersions;
    }
    void RunFrame() { if (provider) provider->RunFrame(); }
    bool ShouldBlockStandbyMode() { return provider && provider->ShouldBlockStandbyMode(); }
    void EnterStandby() { if (provider) provider->EnterStandby(); }
    void LeaveStandby() { if (provider) provider->LeaveStandby(); }
    void Cleanup() {
        // Cleanup joins the backend's threads. They may still call the host.
        if (auto* old=std::exchange(provider,nullptr)) old->Cleanup();
    }

    DriverHandle_t GetDriverHandle() override { return context->GetDriverHandle(); }
    void* GetGenericInterface(const char* version,EVRInitError* error=nullptr) override {
        if (version && !std::strcmp(version,IVRServerDriverHost_Version)) {
            if (error) *error=VRInitError_None;
            return static_cast<IVRServerDriverHost*>(this);
        }
        return context->GetGenericInterface(version,error);
    }

    bool TrackedDeviceAdded(const char* serial,ETrackedDeviceClass cls,ITrackedDeviceServerDriver* device) override {
        // SteamVR may synchronously call Activate. Hold no locks here.
        const bool ok=host->TrackedDeviceAdded(serial,cls,device);
        if (log) {
            char line[160];
            std::snprintf(line,sizeof(line),"PSVRP proxy: device %.80s class=%d accepted=%d",
                serial ? serial : "?",int(cls),int(ok));
            log->Log(line);
        }
        return ok;
    }
    void TrackedDevicePoseUpdated(uint32_t id,const DriverPose_t& pose,uint32_t size) override {
        host->TrackedDevicePoseUpdated(id,pose,size);
        if (log && id<seen.size() && size==sizeof(pose) && pose.poseIsValid && pose.deviceIsConnected &&
            !seen[id].test(std::memory_order_relaxed) && !seen[id].test_and_set(std::memory_order_relaxed)) {
            char line[80];
            std::snprintf(line,sizeof(line),"PSVRP proxy: first valid pose id=%u",id);
            log->Log(line);
        }
    }
    bool PollNextEvent(VREvent_t* event,uint32_t size) override {
        // Poll only on the backend's request, once per call.
        const bool ok=host->PollNextEvent(event,size);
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
