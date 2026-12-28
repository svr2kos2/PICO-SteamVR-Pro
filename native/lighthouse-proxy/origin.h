#pragma once

#include <windows.h>
#include <openvr_driver.h>
#include "psvrp_alignment.h"
#include <atomic>
#include <cwchar>

namespace psvrp::lighthouse {
using namespace vr;

// Temporary calibration reference. SteamVR owns the registration until the end
// of the session, even after a disconnected pose removes it from tracking.
class Origin final : public ITrackedDeviceServerDriver {
    static constexpr auto serial=psvrp::alignment::originSerial;
    enum State { Off, Zero, Axis };
    IVRProperties* properties=nullptr;
    wchar_t request[80]{},axis[80]{};
    std::atomic<TrackedDeviceIndex_t> id{k_unTrackedDeviceIndexInvalid};
    std::atomic<State> state{Off};
    bool registered=false,disconnected=false;

    static bool signaled(const wchar_t* name) {
        // Do not hold the event alive after the requesting client exits.
        const HANDLE event=OpenEventW(SYNCHRONIZE,FALSE,name);
        if (!event) return false;
        const bool result=WaitForSingleObject(event,0)==WAIT_OBJECT_0;
        CloseHandle(event);
        return result;
    }

public:
    void configure(IVRDriverContext* context) {
        wchar_t value[2]{};
        if (GetEnvironmentVariableW(L"PSVRP_ALIGNMENT_ORIGIN",value,2)!=1 || value[0]!=L'1') return;
        properties=static_cast<IVRProperties*>(context->GetGenericInterface(IVRProperties_Version));
        swprintf_s(request,L"Local\\PSVRP_Pro_Origin_1_%u",GetCurrentProcessId());
        swprintf_s(axis,L"Local\\PSVRP_Pro_OriginAxis_1_%u",GetCurrentProcessId());
    }
    void close() {
        state=Off;
        id=k_unTrackedDeviceIndexInvalid;
        registered=disconnected=false;
        properties=nullptr;
    }
    void poll(IVRServerDriverHost* host,IVRDriverLog* log) {
        if (!properties) return;
        const bool active=signaled(request);
        if (!active && (!registered || disconnected)) return;
        state=!active ? Off : signaled(axis) ? Axis : Zero;
        if (!registered) {
            // Activate can be synchronous. Keep this object for all subsequent
            // acquisitions, and never add a second copy on a failed request.
            registered=true;
            if (!host->TrackedDeviceAdded(serial,TrackedDeviceClass_TrackingReference,this)) {
                close();
                if (log) log->Log("PSVRP proxy: virtual origin rejected");
                return;
            }
            if (log) log->Log("PSVRP proxy: virtual origin registered");
        }
        const auto slot=id.load();
        if (slot==k_unTrackedDeviceIndexInvalid) return;
        auto pose=GetPose();
        // Use the real host directly. This synthetic pose must never enter
        // the physical alignment snapshots or receive PSVRP's correction.
        host->TrackedDevicePoseUpdated(slot,pose,sizeof(pose));
        if (!active && log) log->Log("PSVRP proxy: virtual origin disconnected");
        disconnected=!active;
    }
    EVRInitError Activate(uint32_t slot) override {
        if (!properties || !slot || slot>=k_unMaxTrackedDeviceCount) return VRInitError_Driver_Failed;
        CVRPropertyHelpers props(properties);
        const auto c=properties->TrackedDeviceToPropertyContainer(slot);
        if (!c || props.SetStringProperty(c,Prop_TrackingSystemName_String,"lighthouse")!=TrackedProp_Success)
            return VRInitError_Driver_Failed;
        props.SetStringProperty(c,Prop_SerialNumber_String,serial);
        props.SetStringProperty(c,Prop_ModelNumber_String,"PSVRP Lighthouse Origin");
        props.SetStringProperty(c,Prop_ManufacturerName_String,"PSVRP");
        props.SetStringProperty(c,Prop_RenderModelName_String,"{psvrp_pro}/rendermodels/psvrp_pro_hidden");
        props.SetBoolProperty(c,Prop_CanUnifyCoordinateSystemWithHmd_Bool,false);
        id=slot;
        return VRInitError_None;
    }
    void Deactivate() override { id=k_unTrackedDeviceIndexInvalid; }
    void EnterStandby() override {}
    void* GetComponent(const char*) override { return nullptr; }
    void DebugRequest(const char*,char* response,uint32_t size) override {
        if (response && size) *response='\0';
    }
    DriverPose_t GetPose() override {
        const auto current=state.load();
        DriverPose_t pose{};
        pose.qWorldFromDriverRotation.w=pose.qDriverFromHeadRotation.w=pose.qRotation.w=1;
        pose.deviceIsConnected=pose.poseIsValid=current!=Off;
        pose.result=current!=Off ? TrackingResult_Running_OK : TrackingResult_Uninitialized;
        if (current==Axis) pose.vecPosition[0]=.5;
        return pose;
    }
};
} // namespace psvrp::lighthouse
