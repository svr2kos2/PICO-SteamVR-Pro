#include "reference_scene.hpp"
#include <iostream>
#include <stdexcept>

namespace {
using namespace reference;

Vec3 apply(const Transform& t, Vec3 v, double w) {
    Vec3 out{};
    for (std::size_t i = 0; i < 3; ++i)
        out[i] = t[i][0]*v[0] + t[i][1]*v[1] + t[i][2]*v[2] + t[i][3]*w;
    return out;
}

void check(bool ok, const char* msg) {
    if (!ok) throw std::runtime_error(msg);
}

void exercise() {
    MockHost host;
    for (const auto& d : scene) {
        check(host.register_device(d), "registration rejected");
        check(apply(standing_from_raw, d.raw, 1) == d.standing, "wrong point transform");
    }
    check(apply(standing_from_raw, {0,0,-1}, 0) == Vec3{-1,0,0}, "wrong yaw or translated vector");
    check(apply(standing_from_raw, {0,0,0}, 1) != scene[0].standing, "station used as origin");
    auto duplicate = scene[1];
    duplicate.id = 25;
    duplicate.serial = "OTHER-R";
    check(!host.register_device(duplicate), "duplicate right role accepted");
    check(!host.register_device(scene[2]), "tracker registered twice");

    const std::vector<Input> expected{
        {13, Hand::left, Action::trigger, 1.0f},
        {8, Hand::right, Action::stick_x, -0.5f},
        {13, Hand::left, Action::trigger, 0.0f},
    };
    for (const auto& e : expected) check(host.submit_input(e), "controller input lost");
    check(!host.submit_input({13, Hand::right, Action::trigger, 1}), "crossed roles");
    check(!host.submit_input({5, Hand::left, Action::trigger, 1}), "tracker treated as hand");
    check(host.inputs == expected, "input changed or duplicated");

    check(host.send_haptic(Hand::right, .25f) && host.send_haptic(Hand::left, .75f), "haptic lost");
    check(!host.send_haptic(Hand::none, 1), "haptic routed without a hand");
    check(host.haptics == std::vector<Haptic>{{8, Hand::right, .25f}, {13, Hand::left, .75f}},
          "wrong haptic target");
}
} // namespace

int main() {
    try {
        exercise();
        std::cout << "Synthetic scene OK: 5 devices, two hands, known transform (no SteamVR)\n";
        return 0;
    } catch (const std::exception& e) {
        std::cerr << "Synthetic scene: " << e.what() << '\n';
        return 1;
    }
}
