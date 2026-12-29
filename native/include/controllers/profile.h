#pragma once

#include <openvr_driver.h>
#include <array>
#include <memory>
#include <span>
#include <string_view>

namespace psvrp::controllers {
// Component names are backend-specific. Roles describe the few controls
// that the fusion layer itself consumes, independently of their paths.
enum class Kind { Button, Scalar, Axis, Skeleton, Haptic };
enum class Role { None, Trigger, StickX, StickY };
struct Component {
    const char* path;
    Kind kind;
    float threshold=1; // Strict pickup threshold. 1 ignores touch and curl.
    Role role=Role::None;
};
struct InputLayout {
    std::span<const Component> components;
    vr::EVRSkeletalTrackingLevel tracking;
    const char* haptic;
    float triggerPress,triggerRelease;

    constexpr bool valid() const {
        if (tracking!=vr::VRSkeletalTracking_Estimated && tracking!=vr::VRSkeletalTracking_Partial &&
            tracking!=vr::VRSkeletalTracking_Full) return false;
        if (!(triggerRelease>=0 && triggerRelease<triggerPress && triggerPress<=1)) return false;
        if (haptic && (!std::string_view(haptic).starts_with("/output/") || !haptic[8])) return false;
        bool x=false,y=false,digital=false,analog=false;
        for (size_t i=0;i<components.size();++i) {
            const auto& c=components[i];
            if (!c.path || !std::string_view(c.path).starts_with("/input/") || !c.path[7] ||
                std::string_view(c.path).starts_with("/input/skeleton/") ||
                std::string_view(c.path).starts_with("/input/psvrp_") ||
                !(c.threshold>=0 && c.threshold<=1) || c.kind==Kind::Skeleton || c.kind==Kind::Haptic)
                return false;
            for (size_t j=0;j<i;++j)
                if (std::string_view(c.path)==components[j].path) return false;
            if (c.role==Role::StickX || c.role==Role::StickY) {
                auto& found=c.role==Role::StickX ? x : y;
                if (found || c.kind!=Kind::Axis) return false;
                found=true;
            } else if (c.role==Role::Trigger) {
                auto& found=c.kind==Kind::Button ? digital : analog;
                if (found || c.kind==Kind::Axis) return false;
                found=true;
            }
        }
        return x==y;
    }
};

// Offsets in metres from /pose/raw. The laser rotation is applied in
// X, Y, Z order in the same local space, with angles in degrees.
struct Tip {
    float x,y,z;
    float pitch,yaw,roll;
};
using Grip=std::array<double,3>;
struct Side {
    const char *modelNumber,*renderModel,*opticalModel;
    Grip grip;
    Tip tip;
};
struct Profile {
    std::wstring_view id;
    const char *label,*manufacturer,*controllerType,*registeredPrefix,*resourceRoot,*stockInput;
    std::span<const vr::EVRControllerAxisType> axes;
    Side sides[2];
    InputLayout inputs;
    bool (*validSerial)(std::wstring_view);
};

struct Device {
    const Profile* profile=nullptr;
    char serial[128]{};
    // Static profiles need no owner. A copied learned device also retains
    // all strings and spans used by its profile until the hand is closed.
    std::shared_ptr<const Profile> owner;
};
} // namespace psvrp::controllers
