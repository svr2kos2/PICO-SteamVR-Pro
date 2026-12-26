#pragma once

#include <algorithm>
#include <array>
#include <cstdint>
#include <string_view>
#include <vector>

namespace reference {
using Vec3 = std::array<double, 3>;
using Transform = std::array<std::array<double, 4>, 3>;
using Id = std::uint32_t;
enum class Kind { index, tracker, base };
enum class Hand { none, left, right };
enum class Action { trigger, stick_x };

// Right handed, metres, +Y up, forward -Z. Maps raw tracking coordinates
// into standing space, not the reverse. +90 degrees about Y then translation.
inline constexpr Transform standing_from_raw{{
    { 0, 0, 1,  1.25 },
    { 0, 1, 0, -0.125},
    {-1, 0, 0, -2.0  },
}};

struct Device {
    Id id;
    std::string_view serial;
    Kind kind;
    Hand hand;
    Vec3 raw, standing;
};

// Sparse host-assigned indices. Station 0 is not the origin. Independent
// ground truth uses exact binary fractions and never derives from test code.
inline constexpr Device scene[] = {
    {15, "BASE-0",  Kind::base,    Hand::none,  {-2,   2.5,   -1.5},   {-0.25, 2.375,  0}},
    { 8, "INDEX-R", Kind::index,   Hand::right, {0.25, 1.5,   -0.375}, {0.875, 1.375, -2.25}},
    { 5, "WAIST",   Kind::tracker, Hand::none,  {0.125,0.875,  0.25},  {1.5,   0.75,  -2.125}},
    {13, "INDEX-L", Kind::index,   Hand::left,  {-0.5, 1.25,  -0.125}, {1.125, 1.125, -1.5}},
    { 3, "BASE-1",  Kind::base,    Hand::none,  {2.5,  2.25,   1},     {2.25,  2.125, -4.5}},
};

struct Input {
    Id id;
    Hand hand;
    Action action;
    float value;
    bool operator==(const Input&) const = default;
};

struct Haptic {
    Id id;
    Hand hand;
    float amplitude;
    bool operator==(const Haptic&) const = default;
};

// Pure fixture, no OpenVR ABI. An adapter under test can register devices and
// submit inputs. Haptics flow in the opposite direction, from role to device.
struct MockHost {
    std::vector<Device> devices;
    std::vector<Input> inputs;
    std::vector<Haptic> haptics;

    bool register_device(const Device& d) {
        if (d.id == 0 || d.serial.empty() || ((d.kind == Kind::index) != (d.hand != Hand::none)))
            return false;
        for (const auto& old : devices)
            if (d.id == old.id || d.serial == old.serial || (d.hand != Hand::none && d.hand == old.hand))
                return false;
        devices.push_back(d);
        return true;
    }

    bool submit_input(Input event) {
        if (event.hand == Hand::none) return false;
        for (const auto& d : devices) {
            if (event.id != d.id || event.hand != d.hand) continue;
            inputs.push_back(event);
            return true;
        }
        return false;
    }

    bool send_haptic(Hand hand, float amplitude) {
        if (hand == Hand::none) return false;
        for (const auto& d : devices) {
            if (d.hand != hand) continue;
            haptics.push_back({d.id, hand, amplitude});
            return true;
        }
        return false;
    }
};
} // namespace reference
