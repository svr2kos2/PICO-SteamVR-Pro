#pragma once
#include <openvr.h>
#include <string>
#include <string_view>

namespace dashboard {
struct BindingTarget {
    const char* app;
    const char* controller;
};

// An offline type can be present without any tracked device of that type.
// SteamVR can edit an installed game's bindings even before it launches.
template<class Settings, class Applications>
BindingTarget bindingTarget(Settings* settings, Applications& apps, const char* scene) {
    constexpr auto vrchat = "steam.app.438100";
    vr::EVRSettingsError error{};
    const bool gestures = settings && settings->GetBool("driver_psvrp_pro", "gestureEditor", &error)
        && error == vr::VRSettingsError_None;
    const char* app = scene;
    if (!app || !*app)
        app = gestures && apps.IsApplicationInstalled(vrchat) ? vrchat : "openvr.component.vrcompositor";
    return {app, gestures ? "psvrp_gestures" : nullptr};
}

// SteamVR 2.19 loads the current controller before selecting the requested
// one. On a type change it clears the binding URI, so the second load is
// skipped and the editor displays the previous controller's action map.
enum class BindingLoad { Waiting, First, Both, Superseded };

inline BindingLoad bindingLoad(std::string_view log, const char* app) {
    constexpr std::string_view selection = "| Setting selected app to app key: ";
    constexpr std::string_view loaded = "| OnBindingConfigLoaded:";
    auto pos = log.find(std::string(selection) + app + ".");
    if (pos == log.npos) return BindingLoad::Waiting;
    if (log.find(selection, pos+1) != log.npos || log.find("| OnWorkshopUploadComplete:", pos) != log.npos)
        return BindingLoad::Superseded;
    pos = log.find(loaded, pos);
    if (pos == log.npos) return BindingLoad::Waiting;
    return log.find(loaded, pos+1) == log.npos ? BindingLoad::First : BindingLoad::Both;
}

// A cold desktop editor only starts listening after OpenBindingUI.
template<class Desktop, class Open>
bool openGestureEditor(Desktop& desktop, Open open) {
    bool attempted = false, opened = false;
    try {
        desktop.connect();
        if (!desktop.ready(150)) {
            attempted = true;
            opened = open();
            if (!desktop.ready(3000)) return opened;
        }
        desktop.show(opened);
        return true;
    } catch (...) {
        return attempted ? opened : open();
    }
}

int openBindings();
} // namespace dashboard
