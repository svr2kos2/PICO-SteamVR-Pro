#include "provider.h"

extern "C" __declspec(dllexport) void *HmdDriverFactory(const char *name, int *error) {
    if (name && !strcmp(name, vr::IServerTrackedDeviceProvider_Version)) {
        static pvr::Provider provider;
        if (error) *error = vr::VRInitError_None;
        return &provider;
    }
    if (error) *error = vr::VRInitError_Init_InterfaceNotFound;
    return nullptr;
}
