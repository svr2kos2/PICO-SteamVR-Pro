// Process-local SteamVR Input manifest. No overlay or global registration.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <openvr.h>
#include <array>
#include <charconv>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <iomanip>
#include <sstream>
#include <stdexcept>
#include <string>

namespace {
using namespace vr;

void check(EVRInputError err,const char* op) {
    if (err) throw std::runtime_error(std::string(op)+" VRInputError="+std::to_string(err));
}

std::string property(TrackedDeviceIndex_t id,ETrackedDeviceProperty prop) {
    char text[512]{};
    ETrackedPropertyError err{};
    VRSystem()->GetStringTrackedDeviceProperty(id,prop,text,sizeof(text),&err);
    return err==TrackedProp_Success?text:"";
}

struct Hand {
    const char* name;
    ETrackedControllerRole role;
    VRInputValueHandle_t path{};
    VRActionHandle_t pulse{};
    std::array<std::string,3> last{};
};

// Fail closed before sending a pulse. Never fall back to an unrestricted action.
bool matches(const Hand& hand,const InputOriginInfo_t& info,const std::string& serial) {
    auto* vr=VRSystem();
    const auto id=info.trackedDeviceIndex;
    if (!hand.path || info.devicePath!=hand.path || id>=k_unMaxTrackedDeviceCount ||
        vr->GetTrackedDeviceClass(id)!=TrackedDeviceClass_Controller ||
        vr->GetControllerRoleForTrackedDeviceIndex(id)!=hand.role ||
        vr->GetTrackedDeviceIndexForControllerRole(hand.role)!=id ||
        property(id,Prop_ControllerType_String)!="knuckles" ||
        property(id,Prop_TrackingSystemName_String)!="lighthouse" ||
        property(id,Prop_RegisteredDeviceType_String)!="valve/index_controller"+serial) return false;
    for (TrackedDeviceIndex_t other=0;other<k_unMaxTrackedDeviceCount;++other) {
        if (other!=id && vr->IsTrackedDeviceConnected(other) &&
            property(other,Prop_SerialNumber_String)==serial) return false;
    }
    return vr->IsTrackedDeviceConnected(id) && property(id,Prop_SerialNumber_String)==serial;
}

int observe(int seconds,const std::string& target) {
    auto* input=VRInput();
    if (!input) throw std::runtime_error("missing IVRInput");
    wchar_t exe[32768];
    auto len=GetModuleFileNameW(nullptr,exe,32768);
    if (!len || len==32768) throw std::runtime_error("cannot locate actions.json");
    auto manifest=(std::filesystem::path(exe).parent_path()/"actions.json").u8string();
    check(input->SetActionManifestPath(reinterpret_cast<const char*>(manifest.c_str())),"manifest");
    VRActiveActionSet_t set{};
    check(input->GetActionSetHandle("/actions/probe",&set.ulActionSet),"action set");
    Hand hands[]={{"left",TrackedControllerRole_LeftHand},{"right",TrackedControllerRole_RightHand}};
    for (auto& hand:hands) {
        check(input->GetInputSourceHandle((std::string("/user/hand/")+hand.name).c_str(),&hand.path),"hand");
        if (!hand.path) throw std::runtime_error("invalid hand path");
        if (!target.empty()) check(input->GetActionHandle((std::string("/actions/probe/out/")+hand.name).c_str(),
                                                        &hand.pulse),"haptic");
    }
    const char* names[]={"trigger","stick","a"};
    VRActionHandle_t actions[3]{};
    for (int i=0;i<3;++i)
        check(input->GetActionHandle((std::string("/actions/probe/in/")+names[i]).c_str(),&actions[i]),names[i]);

    bool seen=false,sent=false;
    auto start=GetTickCount64();
    while (GetTickCount64()-start<seconds*1000ULL) {
        VREvent_t e{};
        while (VRSystem()->PollNextEvent(&e,sizeof(e))) {
            if (e.eventType==VREvent_Quit) {
                VRSystem()->AcknowledgeQuit_Exiting();
                return 2;
            }
        }
        check(input->UpdateActionState(&set,sizeof(set),1),"update");
        auto ms=GetTickCount64()-start;
        for (auto& hand:hands) for (int i=0;i<3;++i) {
            InputAnalogActionData_t v{};
            if (i==2) {
                InputDigitalActionData_t b{};
                check(input->GetDigitalActionData(actions[i],&b,sizeof(b),hand.path),names[i]);
                v.bActive=b.bActive; v.activeOrigin=b.activeOrigin; v.x=b.bState?1.f:0.f;
            } else check(input->GetAnalogActionData(actions[i],&v,sizeof(v),hand.path),names[i]);
            std::ostringstream out;
            out << R"("kind":"action","hand":)" << std::quoted(hand.name)
                << R"(,"action":)" << std::quoted(names[i]) << R"(,"active":)" << std::boolalpha << v.bActive;
            if (v.bActive && v.activeOrigin) {
                InputOriginInfo_t info{};
                check(input->GetOriginTrackedDeviceInfo(v.activeOrigin,&info,sizeof(info)),"origin");
                auto id=info.trackedDeviceIndex;
                auto serial=property(id,Prop_SerialNumber_String);
                if (!std::isfinite(v.x) || !std::isfinite(v.y)) throw std::runtime_error("non-finite input");
                out << R"(,"origin":")" << v.activeOrigin << R"(","id":)" << id
                    << R"(,"serial":)" << std::quoted(serial) << R"(,"controller":)"
                    << std::quoted(property(id,Prop_ControllerType_String))
                    << std::fixed << std::setprecision(3) << R"(,"x":)" << v.x << R"(,"y":)" << v.y;
                seen=true;
                if (!sent && !target.empty() && serial==target && ms>=250 && matches(hand,info,target)) {
                    check(input->TriggerHapticVibrationAction(hand.pulse,0.f,.06f,120.f,.2f,hand.path),"pulse");
                    sent=true;
                    std::printf("{\"ms\":%llu,\"kind\":\"haptic\",\"id\":%u,\"serial\":\"%s\",\"submitted\":true}\n",
                                ms,id,target.c_str());
                }
            }
            if (hand.last[i]!=out.str()) {
                hand.last[i]=out.str();
                std::printf("{\"ms\":%llu,%s}\n",ms,hand.last[i].c_str());
                std::fflush(stdout);
            }
        }
        Sleep(10);
    }
    if (!target.empty() && !sent) throw std::runtime_error("no unique active physical Index match; no pulse sent");
    if (!seen) throw std::runtime_error("no active action origins");
    return 0;
}
} // namespace

int main(int argc,char** argv) try {
    constexpr auto usage="Usage: knuckles-actions.exe --actions --seconds 1..120 [--haptic LHR-XXXXXXXX]";
    if ((argc!=4 && argc!=6) || std::strcmp(argv[1],"--actions") || std::strcmp(argv[2],"--seconds"))
        throw std::runtime_error(usage);
    int seconds=0;
    auto end=argv[3]+std::strlen(argv[3]);
    auto parsed=std::from_chars(argv[3],end,seconds);
    if (parsed.ec!=std::errc{} || parsed.ptr!=end || seconds<1 || seconds>120) throw std::runtime_error(usage);
    std::string target;
    if (argc==6) {
        target=argv[5];
        if (std::strcmp(argv[4],"--haptic") || !target.starts_with("LHR-") || target.size()!=12 ||
            target.find_first_not_of("0123456789abcdefABCDEF",4)!=std::string::npos) throw std::runtime_error(usage);
    }
    vr::EVRInitError err{};
    if (!vr::VR_Init(&err,vr::VRApplication_Background) || err)
        throw std::runtime_error(vr::VR_GetVRInitErrorAsEnglishDescription(err));
    struct Cleanup { ~Cleanup() { vr::VR_Shutdown(); } } cleanup;
    return observe(seconds,target);
} catch (const std::exception& e) {
    std::fprintf(stderr,"knuckles-actions: %s\n",e.what());
    return 1;
}
