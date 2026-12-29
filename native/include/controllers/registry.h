#pragma once
#include "index.h"
#include "learned.h"
#include <windows.h>

namespace psvrp::controllers {
// Static descriptors. The reserved "learned" id requires a per-side layout.
// Register the same id in the core's discovery and resource staging code.
inline constexpr const Profile* supported[]{&index};
static_assert([] {
    for (size_t i=0;i<std::size(supported);++i) {
        const auto& p=*supported[i];
        if (p.id.empty() || p.id==L"learned" || p.id.size()>=32 ||
            p.id.find_first_not_of(L"abcdefghijklmnopqrstuvwxyz0123456789-_")!=p.id.npos ||
            !p.inputs.valid() ||
            p.axes.size()>vr::k_unControllerStateAxisCount) return false;
        for (size_t j=0;j<i;++j) if (supported[j]->id==p.id) return false;
    }
    return true;
}(),"Invalid controller profile");

struct Session {
    Device devices[2];
    unsigned mask=0;
};

inline constexpr const wchar_t* serialKeys[]{L"PSVRP_FUSION_LEFT",L"PSVRP_FUSION_RIGHT"};
inline constexpr const wchar_t* profileKeys[]{L"PSVRP_FUSION_LEFT_PROFILE",L"PSVRP_FUSION_RIGHT_PROFILE"};
inline constexpr const wchar_t* layoutKeys[]{L"PSVRP_FUSION_LEFT_LAYOUT",L"PSVRP_FUSION_RIGHT_LAYOUT"};
inline bool sameFamily(const Profile& a,const Profile& b) {
    return &a==&b || (a.id==L"learned" && b.id==a.id &&
        !std::strcmp(a.controllerType,b.controllerType) && !std::strcmp(a.resourceRoot,b.resourceRoot) &&
        !std::strcmp(a.stockInput,b.stockInput));
}
inline Session requested() {
    Session result;
    for (int side=0;side<2;++side) {
        wchar_t id[32]{},value[128]{};
        const auto length=GetEnvironmentVariableW(profileKeys[side],id,32);
        if (!length || length>=std::size(id)) continue;
        const auto n=GetEnvironmentVariableW(serialKeys[side],value,128);
        if (!n || n>=std::size(value) || std::wstring_view(value,n).find_first_not_of(
            L"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz-_.")!=std::wstring_view::npos)
            continue;
        Device device;
        for (size_t i=0;i<n;++i) device.serial[i]=static_cast<char>(value[i]);
        if (std::wstring_view(id)==L"learned" && learned::serial(value)) {
            device.owner=learned::load(layoutKeys[side],side,device.serial);
            device.profile=device.owner.get();
        } else {
            for (const auto* p:supported) if (p->id==id && p->validSerial(value)) device.profile=p;
        }
        if (!device.profile) continue;
        result.devices[side]=std::move(device);
        result.mask|=1u<<side;
    }
    // One staged input profile per session. Never bind a second model
    // to the first one's input resources, or attach one serial twice.
    const auto& [left,right]=result.devices;
    if (result.mask==3 && (!sameFamily(*left.profile,*right.profile) || !_stricmp(left.serial,right.serial))) return {};
    return result;
}
} // namespace psvrp::controllers
