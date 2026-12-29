#pragma once
#include "profile.h"

namespace psvrp::controllers {
namespace index_detail {
inline constexpr Component components[]{
    {"/input/system/click",Kind::Button,0}, {"/input/system/touch",Kind::Button},
    {"/input/a/click",Kind::Button,0}, {"/input/a/touch",Kind::Button},
    {"/input/b/click",Kind::Button,0}, {"/input/b/touch",Kind::Button},
    {"/input/trigger/click",Kind::Button,0,Role::Trigger}, {"/input/trigger/touch",Kind::Button},
    {"/input/trigger/value",Kind::Scalar,.1f,Role::Trigger},
    {"/input/grip/touch",Kind::Button}, {"/input/grip/value",Kind::Scalar},
    {"/input/grip/force",Kind::Scalar,.1f},
    {"/input/thumbstick/click",Kind::Button,0}, {"/input/thumbstick/touch",Kind::Button},
    {"/input/thumbstick/x",Kind::Axis,.15f,Role::StickX}, {"/input/thumbstick/y",Kind::Axis,.15f,Role::StickY},
    {"/input/trackpad/touch",Kind::Button}, {"/input/trackpad/force",Kind::Scalar,.1f},
    {"/input/trackpad/x",Kind::Axis}, {"/input/trackpad/y",Kind::Axis},
    {"/input/finger/index",Kind::Scalar}, {"/input/finger/middle",Kind::Scalar},
    {"/input/finger/ring",Kind::Scalar}, {"/input/finger/pinky",Kind::Scalar},
};
inline constexpr vr::EVRControllerAxisType axes[]{
    vr::k_eControllerAxis_Joystick,vr::k_eControllerAxis_Trigger,vr::k_eControllerAxis_TrackPad
};
inline bool validSerial(std::wstring_view value) {
    return value.size()==12 && value.starts_with(L"LHR-") &&
           value.find_first_not_of(L"0123456789ABCDEF",4)==value.npos;
}
} // namespace index_detail

inline constexpr Profile index{
    L"index","Index","Valve","knuckles","valve/index_controller","indexcontroller",
    "{indexcontroller}/input/index_controller_profile.json",index_detail::axes,
    {
        {"Knuckles Left","{indexcontroller}valve_controller_knu_1_0_left",
         "{psvrp_pro}/rendermodels/psvrp_index_left",
         {-.003851,.003715,.075948},{.006f,-.015f,.020f,-40,-5,0}},
        {"Knuckles Right","{indexcontroller}valve_controller_knu_1_0_right",
         "{psvrp_pro}/rendermodels/psvrp_index_right",
         {.003851,.003715,.075948},{-.006f,-.015f,.020f,-40,5,0}},
    },
    {index_detail::components,vr::VRSkeletalTracking_Partial,"/output/haptic",.65f,.60f},
    index_detail::validSerial
};
} // namespace psvrp::controllers
