#include "../dashboard/bindings.h"
#include <cstring>
#include <stdexcept>

namespace {
using namespace vr;
struct Settings {
    bool enabled;
    bool GetBool(const char* section, const char* key, EVRSettingsError*) const {
        return enabled && !std::strcmp(section,"driver_psvrp_pro") && !std::strcmp(key,"gestureEditor");
    }
};

struct Applications {
    bool installed;
    bool IsApplicationInstalled(const char* key) const {
        return installed && !std::strcmp(key, "steam.app.438100");
    }
};

struct Desktop {
    int waits, shown = 0;
    bool coldStart = false;
    void connect() const { if (waits < 0) throw std::runtime_error("unavailable"); }
    bool ready(int) { return waits-- == 0; }
    void show(bool launched) { ++shown; coldStart = launched; }
};
} // namespace

int main() {
    using namespace dashboard;
    Settings settings{false};
    Applications apps{true};
    auto ordinary = bindingTarget(&settings, apps, nullptr);
    if (ordinary.controller || std::strcmp(ordinary.app, "openvr.component.vrcompositor")) return 1;
    settings.enabled = true;
    auto idle = bindingTarget(&settings, apps, nullptr);
    if (!idle.controller || std::strcmp(idle.controller, "psvrp_gestures") ||
        std::strcmp(idle.app, "steam.app.438100")) return 2;
    auto game = bindingTarget(&settings, apps, "steam.app.1234");
    if (!game.controller || std::strcmp(game.controller, "psvrp_gestures") ||
        std::strcmp(game.app, "steam.app.1234")) return 3;
    apps.installed = false;
    auto system = bindingTarget(&settings, apps, "");
    if (!system.controller || std::strcmp(system.controller, "psvrp_gestures") ||
        std::strcmp(system.app, "openvr.component.vrcompositor")) return 9;

    int opens = 0;
    auto open = [&] { ++opens; return true; };
    Desktop warm{0}, cold{1}, timeout{2}, unavailable{-1};
    if (!openGestureEditor(warm, open) || opens || warm.shown != 1 || warm.coldStart) return 4;
    if (!openGestureEditor(cold, open) || opens != 1 || cold.shown != 1 || !cold.coldStart) return 5;
    if (!openGestureEditor(timeout, open) || opens != 2 || timeout.shown) return 6;
    if (!openGestureEditor(unavailable, open) || opens != 3 || unavailable.shown) return 7;
    if (openGestureEditor(unavailable, [] { return false; })) return 8;
    std::string log = "| OnBindingConfigLoaded: previous\n";
    if (bindingLoad(log, idle.app) != BindingLoad::Waiting) return 10;
    log += "| Setting selected app to app key: steam.app.438100.\n| OnBindingConfigLoaded: Index\n";
    if (bindingLoad(log, idle.app) != BindingLoad::First) return 11;
    if (bindingLoad(log, game.app) != BindingLoad::Waiting) return 12;
    if (bindingLoad(log + "| Setting selected app to app key: other.", idle.app) != BindingLoad::Superseded) return 13;
    if (bindingLoad(log + "| OnBindingConfigLoaded: gestures", idle.app) != BindingLoad::Both) return 14;
}
