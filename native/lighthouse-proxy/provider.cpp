#include <windows.h>
#include <filesystem>
#include "bridge.h"
#include <shared_mutex>

namespace {
using namespace vr;
using namespace psvrp::lighthouse;
std::shared_mutex pulseLock;
Bridge* active=nullptr;

bool exclusive(IVRDriverContext* context) {
    // Driver defaults are lower priority than the user's settings. Refuse
    // to take ownership if SteamVR may also start its native provider.
    if (GetModuleHandleW(L"driver_lighthouse.dll")) return false;
    auto* settings=query<IVRSettings>(context,IVRSettings_Version);
    auto* manager=query<IVRDriverManager>(context,IVRDriverManager_Version);
    if (!settings || !manager) return false;
    EVRSettingsError error=VRSettingsError_None;
    if (settings->GetBool("driver_lighthouse","enable",&error) || error!=VRSettingsError_None)
        return false;
    for (DriverId_t i=0; i<manager->GetDriverCount(); ++i) {
        char name[256]{};
        const auto length=manager->GetDriverName(i,name,sizeof(name));
        if (length && length<=sizeof(name) && !std::strcmp(name,"lighthouse"))
            return !manager->IsEnabled(i);
    }
    return false;
}

class Proxy final : public IServerTrackedDeviceProvider {
    Bridge bridge;
    // SteamVR retains the original device pointers. Keep the backend module
    // resident for this vrserver's lifetime, including final Deactivate calls.
    HMODULE module=nullptr;
    IVRDriverLog* log=nullptr;

    EVRInitError fail(const char* reason,int code=0) {
        if (log) {
            char line[192];
            std::snprintf(line,sizeof(line),"PSVRP proxy: unavailable: %s (%d)",reason,code);
            log->Log(line);
        }
        return VRInitError_Driver_Failed;
    }

public:
    EVRInitError Init(IVRDriverContext* context) override try {
        log=query<IVRDriverLog>(context,IVRDriverLog_Version);
        wchar_t enabled[2]{};
        if (GetEnvironmentVariableW(L"PSVRP_LIGHTHOUSE_SESSION",enabled,2)!=1 || enabled[0]!=L'1')
            return fail("not a PSVRP proxy session");
        if (!module) {
            if (!exclusive(context)) return fail("lighthouse not exclusively disabled");
            // Only load the installed backend next to this SteamVR runtime.
            // Do not search PATH, the current directory or a bundled copy.
            wchar_t path[32768];
            const auto n=GetModuleFileNameW(nullptr,path,static_cast<DWORD>(std::size(path)));
            if (!n || n>=std::size(path)) return fail("runtime path",int(GetLastError()));
            const std::filesystem::path server(path);
            if (_wcsicmp(server.filename().c_str(),L"vrserver.exe")) return fail("not vrserver");
            auto dll=server.parent_path().parent_path().parent_path()
                / L"drivers/lighthouse/bin/win64/driver_lighthouse.dll";
            module=LoadLibraryExW(dll.c_str(),nullptr,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
            if (!module) return fail("load installed driver",int(GetLastError()));
        }
        using Factory=void* (*)(const char*,int*);
        const auto factory=reinterpret_cast<Factory>(GetProcAddress(module,"HmdDriverFactory"));
        if (!factory) return fail("HmdDriverFactory",int(GetLastError()));
        int error=0;
        auto* backend=static_cast<IServerTrackedDeviceProvider*>(
            factory(IServerTrackedDeviceProvider_Version,&error));
        if (!backend) return fail("provider interface",error);
        const auto result=bridge.init(context,backend);
        if (result!=VRInitError_None) return fail("backend init",int(result));
        { std::unique_lock guard(pulseLock); active=&bridge; }
        if (log) log->Log("PSVRP proxy: installed lighthouse provider ready");
        return VRInitError_None;
    } catch (...) {
        return fail("provider initialization exception");
    }
    void Cleanup() override {
        { std::unique_lock guard(pulseLock); active=nullptr; }
        bridge.Cleanup();
        if (log) log->Log("PSVRP proxy: backend stopped");
        log=nullptr;
    }
    const char* const* GetInterfaceVersions() override { return bridge.GetInterfaceVersions(); }
    void RunFrame() override { bridge.RunFrame(); }
    bool ShouldBlockStandbyMode() override { return bridge.ShouldBlockStandbyMode(); }
    void EnterStandby() override { bridge.EnterStandby(); }
    void LeaveStandby() override { bridge.LeaveStandby(); }
};
}

extern "C" __declspec(dllexport) unsigned PSVRPFusionPulseV1(const psvrp::hands::Snapshot* frame,
        const psvrp::routes::Snapshot* sample,uint64_t now,int visibility) {
    std::shared_lock guard(pulseLock);
    return active ? active->pulse(frame,sample,now,visibility) : 0;
}

extern "C" __declspec(dllexport) unsigned PSVRPFusionButtonsV1() {
    std::shared_lock guard(pulseLock);
    return active ? active->buttonState() : 0;
}

extern "C" __declspec(dllexport) void* HmdDriverFactory(const char* version,int* error) {
    if (version && !std::strcmp(version,vr::IServerTrackedDeviceProvider_Version)) {
        static Proxy proxy;
        if (error) *error=vr::VRInitError_None;
        return &proxy;
    }
    if (error) *error=vr::VRInitError_Init_InterfaceNotFound;
    return nullptr;
}
