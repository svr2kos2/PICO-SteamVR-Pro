#pragma once
#include "pvr1_windows.hpp"
#include <openvr.h>
#include <d3d11.h>
#include <wrl/client.h>
#include <algorithm>
#include <charconv>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <memory>
#include <stdexcept>
#include <vector>

namespace scene_test {
using namespace vr;
using Microsoft::WRL::ComPtr;
using Clock = std::chrono::steady_clock;
using Handle = std::unique_ptr<void, decltype(&CloseHandle)>;

inline void require(bool ok, const char* message) {
    if (!ok) throw std::runtime_error(message);
}

inline void check(HRESULT result, const char* message) {
    if (FAILED(result)) {
        std::fprintf(stderr,"HRESULT=0x%08lx\n",static_cast<unsigned long>(result));
        throw std::runtime_error(message);
    }
}

// Obtain the PID from the live driver's receipt, never from a stale log file.
// Only map for the duration of this check, so we don't prevent session cleanup.
inline DWORD serverId() {
    Handle file(OpenFileMappingW(FILE_MAP_READ,FALSE,pvr1::mapping_name),CloseHandle);
    require(file!=nullptr,"No live PSVRP Pro mapping");
    std::unique_ptr<void,decltype(&UnmapViewOfFile)> view(
        MapViewOfFile(file.get(),FILE_MAP_READ,0,0,sizeof(pvr1::Layout)),UnmapViewOfFile);
    require(view!=nullptr,"Cannot read PSVRP session");
    auto& layout=*static_cast<pvr1::Layout*>(view.get());
    require(pvr1::configured(layout) &&
            pvr1::Atomic(layout.applied.tag).load(std::memory_order_acquire)==pvr1::xrf1 &&
            layout.owner!=0,"No activated PSVRP HMD");
    return layout.owner;
}

inline Handle server(DWORD pid) {
    Handle process(OpenProcess(SYNCHRONIZE|PROCESS_QUERY_LIMITED_INFORMATION,FALSE,pid),CloseHandle);
    require(process!=nullptr,"PSVRP server not running");
    wchar_t name[32768];
    DWORD size=static_cast<DWORD>(std::size(name));
    require(QueryFullProcessImageNameW(process.get(),0,name,&size)!=0,"Cannot identify vrserver");
    const std::filesystem::path path(name);
    require(!_wcsicmp(path.filename().c_str(),L"vrserver.exe"),"PVR1 owner is not vrserver");
    // Keep the loader on the running server's SteamVR installation. Process-local only.
    const auto runtime=path.parent_path().parent_path().parent_path();
    require(SetEnvironmentVariableW(L"VR_OVERRIDE",runtime.c_str())!=0,"Cannot select runtime");
    return process;
}

struct Session {
    IVRSystem* system;
    explicit Session(EVRApplicationType type) {
        EVRInitError err=VRInitError_None;
        system=VR_Init(&err,type);
        require(system && err==VRInitError_None,VR_GetVRInitErrorAsEnglishDescription(err));
    }
    void verify() const {
        char id[256]{};
        ETrackedPropertyError error{};
        system->GetStringTrackedDeviceProperty(k_unTrackedDeviceIndex_Hmd,
            Prop_SerialNumber_String,id,sizeof(id),&error);
        require(error==TrackedProp_Success && !std::strcmp(id,"PSVRP-PRO-HMD-1"),
                "Expected PSVRP-PRO-HMD-1, refusing any other HMD");
    }
    ~Session() { VR_Shutdown(); }
};

// Keep manual test scenes out of other HMD sessions and active games.
template<class Draw>
int runScene(Draw draw,int seconds) {
    const DWORD pid=serverId();
    auto process=server(pid);
    {
        // Background init fails when the server isn't already running.
        Session preflight(VRApplication_Background);
        preflight.verify();
        auto* apps=VRApplications();
        require(apps && apps->GetCurrentSceneProcessId()==0,"Another scene is active");
    }
    require(serverId()==pid && WaitForSingleObject(process.get(),0)==WAIT_TIMEOUT,
            "PSVRP session changed");
    Session scene(VRApplication_Scene);
    scene.verify();
    return draw(scene.system,process.get(),seconds);
}
} // namespace scene_test
