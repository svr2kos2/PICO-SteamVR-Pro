// Read-only JSON Lines observer. Match devices across launches by serial, not id.
#include <openvr.h>
#include <array>
#include <charconv>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <sstream>
#include <string>
#include <thread>

namespace {
using namespace vr;
using Clock=std::chrono::steady_clock;

std::string quoted(const char* value) {
    if (!value) return "null";
    std::string out="\"";
    for (; *value; ++value) {
        const auto ch=static_cast<unsigned char>(*value);
        if (ch<32) {
            char escape[7];
            std::snprintf(escape,sizeof(escape),"\\u%04x",unsigned(ch));
            out+=escape;
        } else {
            if (ch=='"' || ch=='\\') out+='\\';
            out+=*value;
        }
    }
    return out+'"';
}

std::string device(IVRSystem& vr,TrackedDeviceIndex_t id,ETrackedDeviceClass type,
                   const TrackedDevicePose_t& pose) {
    char value[k_unMaxPropertyStringSize]{};
    auto property=[&](ETrackedDeviceProperty prop) {
        ETrackedPropertyError err{};
        vr.GetStringTrackedDeviceProperty(id,prop,value,sizeof(value),&err);
        return quoted(err==TrackedProp_Success?value:nullptr);
    };
    std::ostringstream out;
    out << R"("kind":"device","id":)" << id << R"(,"class":)" << type
        << R"(,"serial":)" << property(Prop_SerialNumber_String)
        << R"(,"tracking":)" << property(Prop_TrackingSystemName_String)
        << R"(,"model":)" << property(Prop_ModelNumber_String)
        << R"(,"render_model":)" << property(Prop_RenderModelName_String)
        << R"(,"controller":)" << property(Prop_ControllerType_String)
        << R"(,"profile":)" << property(Prop_InputProfilePath_String)
        << R"(,"role":)" << vr.GetControllerRoleForTrackedDeviceIndex(id)
        << R"(,"hint":)" << vr.GetInt32TrackedDeviceProperty(id,Prop_ControllerRoleHint_Int32)
        << R"(,"connected":)" << std::boolalpha << pose.bDeviceIsConnected
        << R"(,"valid":)" << pose.bPoseIsValid
        << R"(,"result":)" << pose.eTrackingResult;
    const auto registered=property(Prop_RegisteredDeviceType_String);
    out << R"(,"registered":)" << registered;
    if (type==TrackedDeviceClass_GenericTracker && registered!="null" && *value && VRSettings()) {
        const auto key=std::string("/devices/")+value;
        EVRSettingsError err{};
        VRSettings()->GetString(k_pch_Trackers_Section,key.c_str(),value,sizeof(value),&err);
        out << R"(,"configured_role":)" << quoted(err==VRSettingsError_None?value:nullptr);
    }
    return out.str();
}

// Legacy controller state is an extra observation, not proof of game action bindings.
std::string input(IVRSystem& vr,TrackedDeviceIndex_t id) {
    VRControllerState_t state{};
    std::ostringstream out;
    out << R"("kind":"legacy","id":)" << id;
    if (!vr.GetControllerState(id,&state,sizeof(state))) return out.str()+R"(,"available":false)";
    out << R"(,"available":true,"pressed":")" << std::hex << state.ulButtonPressed
        << R"(","touched":")" << state.ulButtonTouched << R"(","axes":[)" << std::dec;
    const char* separator="";
    for (auto axis:state.rAxis) {
        out << separator;
        if (std::isfinite(axis.x) && std::isfinite(axis.y)) out << '[' << axis.x << ',' << axis.y << ']';
        else out << "null";
        separator=",";
    }
    return out.str()+']';
}

int observe(IVRSystem& vr,int seconds) {
    const auto start=Clock::now(),end=start+std::chrono::seconds(seconds);
    auto emit=[&](const std::string& fields) {
        auto ms=std::chrono::duration_cast<std::chrono::milliseconds>(Clock::now()-start).count();
        std::printf("{\"ms\":%lld,%s}\n",static_cast<long long>(ms),fields.c_str());
        std::fflush(stdout);
    };
    std::array<TrackedDevicePose_t,k_unMaxTrackedDeviceCount> poses{};
    std::array<std::string,k_unMaxTrackedDeviceCount> devices,inputs;
    while (Clock::now()<end) {
        VREvent_t event{};
        while (vr.PollNextEvent(&event,sizeof(event))) {
            const auto e=static_cast<EVREventType>(event.eventType);
            const bool button=e>=VREvent_ButtonPress && e<=VREvent_ButtonUntouch;
            if ((e>=VREvent_TrackedDeviceActivated && e<=VREvent_TrackedDeviceRoleChanged) ||
                (e>=VREvent_Input_HapticVibration && e<=VREvent_Input_BindingsUpdated) ||
                e==VREvent_DashboardActivated || e==VREvent_DashboardDeactivated || button || e==VREvent_Quit) {
                std::ostringstream out;
                out << R"("kind":"event","id":)" << event.trackedDeviceIndex
                    << R"(,"event":)" << quoted(vr.GetEventTypeNameFromEnum(e));
                if (button) out << R"(,"button":)" << event.data.controller.button;
                emit(out.str());
            }
            if (e==VREvent_Quit) {
                vr.AcknowledgeQuit_Exiting();
                return 2;
            }
        }
        vr.GetDeviceToAbsoluteTrackingPose(TrackingUniverseStanding,0,poses.data(),k_unMaxTrackedDeviceCount);
        for (TrackedDeviceIndex_t i=0;i<k_unMaxTrackedDeviceCount;++i) {
            const auto type=vr.GetTrackedDeviceClass(i);
            if (type==TrackedDeviceClass_Invalid) {
                if (!devices[i].empty()) emit(R"("kind":"removed","id":)"+std::to_string(i));
                devices[i].clear();
                inputs[i].clear();
                continue;
            }
            auto info=device(vr,i,type,poses[i]);
            if (devices[i]!=info) emit(devices[i]=info);
            if (type==TrackedDeviceClass_Controller && poses[i].bDeviceIsConnected) {
                auto state=input(vr,i);
                if (inputs[i]!=state) emit(inputs[i]=state);
            } else inputs[i].clear();
        }
        std::this_thread::sleep_for(std::chrono::milliseconds(50));
    }
    return 0;
}
} // namespace

int main(int argc,char** argv) {
    int seconds=0;
    if (argc==3 && !std::strcmp(argv[1],"--seconds")) {
        const auto end=argv[2]+std::strlen(argv[2]);
        const auto result=std::from_chars(argv[2],end,seconds);
        if (result.ec!=std::errc{} || result.ptr!=end) seconds=0;
    }
    if (seconds<1 || seconds>120) {
        std::fprintf(stderr,"Usage: lighthouse-probe.exe --seconds 1..120 (running SteamVR only)\n");
        return 1;
    }
    vr::EVRInitError err{};
    auto* system=vr::VR_Init(&err,vr::VRApplication_Background);
    if (!system || err!=vr::VRInitError_None) {
        std::fprintf(stderr,"OpenVR: %s\n",vr::VR_GetVRInitErrorAsEnglishDescription(err));
        return 1;
    }
    const auto status=observe(*system,seconds);
    vr::VR_Shutdown();
    return status;
}
