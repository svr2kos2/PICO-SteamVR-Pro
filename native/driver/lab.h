#pragma once
#include <atomic>
#include <cstdint>

namespace pvr::lab {
enum Flag : uint32_t { BufferPool=1, Scheduling=2, Phase=4 };
inline std::atomic<uint32_t> control{};
// Snapshot on Present. Workers never retain a pointer to the mapping.
inline void update(uint32_t word) noexcept { control.store(word,std::memory_order_release); }
inline bool enabled(Flag flag) noexcept { return (control.load(std::memory_order_acquire)&flag)!=0; }
inline float gazeMargin() noexcept {
    const auto steps=(control.load(std::memory_order_acquire)>>8)&255;
    return steps<=2 ? float(steps)*.25f : 0.f;
}
}
