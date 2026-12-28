#pragma once

#include "pvr1_windows.hpp"
#include <chrono>
#include <mutex>

namespace pvr {
constexpr uint32_t refresh=90;
constexpr auto serial = "PSVRP-PRO-HMD-1";

// Keep the native pose self-contained. No lifetime or pointer into the mapping
// crosses SubmitLayer. Coordinates are right handed, in metres, -Z forward.
struct Pose {
    uint64_t tick{}, id{};
    float xyz[3]{}, xyzw[4]{}, ipd{};

    pvr1::Pose packet() const {
        return {tick, id, {xyz[0], xyz[1], xyz[2], xyzw[0], xyzw[1], xyzw[2], xyzw[3], ipd}};
    }
};

inline bool fresh(const Pose& pose, uint64_t now) {
    return pose.tick && pose.tick <= now && now - pose.tick <= 250;
}

// Host.reset() commits an all-zero POS1 before waiting for a new client.
// read_pose also returns nullopt for a seqlock race. Only a stable zero tick
// is an explicit disconnect; a torn read still gets the normal 250 ms grace.
inline bool poseCleared(pvr1::Header& h) noexcept {
    const auto seq=pvr1::Atomic(h.pose_seq).load(std::memory_order_acquire);
    return !(seq&1u) &&
           !pvr1::Atomic(h.pose_words[0]).load(std::memory_order_acquire) &&
           !pvr1::Atomic(h.pose_words[1]).load(std::memory_order_acquire) &&
           pvr1::Atomic(h.pose_seq).load(std::memory_order_acquire)==seq;
}

inline uint64_t qpcNow() {
    LARGE_INTEGER value;
    QueryPerformanceCounter(&value);
    return static_cast<uint64_t>(value.QuadPart);
}

// Always advance the synthetic scan clock, including during GPU or host stalls.
class Clock {
    using Steady = std::chrono::steady_clock;
    const Steady::time_point origin = Steady::now();
    HANDLE timer = CreateWaitableTimerExW(nullptr, nullptr, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                                         TIMER_MODIFY_STATE | SYNCHRONIZE);
    double elapsed() const {
        return std::chrono::duration<double>(Steady::now() - origin).count();
    }
public:
    Clock() = default;
    Clock(const Clock &) = delete;
    ~Clock() { if (timer) CloseHandle(timer); }
    uint64_t count(float *age = nullptr) const {
        const double n = elapsed()*refresh;
        const uint64_t i = static_cast<uint64_t>(n);
        if (age) *age = static_cast<float>((n - static_cast<double>(i)) / refresh);
        return i;
    }
    void until(uint64_t target,double advance=0.) const {
        const double seconds = double(target)/refresh - elapsed() - advance;
        if (seconds <= 0) return;
        LARGE_INTEGER due{};
        due.QuadPart = -1 - static_cast<LONGLONG>(seconds * 1e7);
        if (timer && SetWaitableTimer(timer, &due, 0, nullptr, nullptr, FALSE))
            WaitForSingleObject(timer, 20);
        else Sleep(static_cast<DWORD>(std::ceil(seconds * 1000)));
    }
};

} // namespace pvr
