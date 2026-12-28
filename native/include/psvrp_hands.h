#pragma once

// Read-only PHN1 snapshot. C++20 on Windows x64, no VR SDK required.
#include <windows.h>
#include <array>
#include <atomic>
#include <bit>
#include <cstddef>
#include <cstdint>
#include <optional>

namespace psvrp::hands {
using std::uint32_t;
using std::uint64_t;
// Third-party clients use the default public mapping. The driver always
// consumes a separate stream so that disabling sharing cannot break input.
inline constexpr wchar_t name[]=L"Local\\PSVRP_Pro_InputHands_1";
inline constexpr wchar_t driver_name[]=L"Local\\PSVRP_Pro_Hands_1";
inline constexpr uint32_t magic=0x314e4850; // PHN1
inline constexpr uint32_t head_valid=1, gaze_valid=2;

struct Joint { float x,y,z,qx,qy,qz,qw; };
struct Hand {
    uint32_t valid; // Bit i covers both position and orientation of joint i.
    float strength;
    Joint joints[26]; // OpenXR order and head tracking space, metres and xyzw.
};
struct Snapshot {
    // Same head and gaze fields as PIN1, sampled with this pair of hands.
    uint32_t sequence, signature, version, size;
    uint32_t pid, flags;
    uint64_t tick_ms, pose_id, pose_ns;
    float position[3], rotation[4], ipd_m;
    uint64_t gaze_ns;
    float gaze_rotation[4], gaze_in_head[3];
    uint32_t reserved[3];
    uint64_t sample_ns;
    Hand hands[2]; // Left, right. No tracking = valid mask zero.
};
static_assert(sizeof(Joint)==28 && sizeof(Hand)==736 && offsetof(Hand,joints)==8);
static_assert(sizeof(Snapshot)==1608 && offsetof(Snapshot,pose_ns)==40 &&
              offsetof(Snapshot,gaze_ns)==80 && offsetof(Snapshot,gaze_in_head)==104 &&
              offsetof(Snapshot,sample_ns)==128 && offsetof(Snapshot,hands)==136);
static_assert(std::atomic_ref<const uint32_t>::is_always_lock_free);

class Reader {
    HANDLE file=nullptr;
    const uint32_t* view=nullptr;

public:
    Reader()=default;
    Reader(const Reader&)=delete;
    Reader& operator=(const Reader&)=delete;
    ~Reader() {
        if (view) UnmapViewOfFile(view);
        if (file) CloseHandle(file);
    }

    // Retry if the producer has not started. An existing view also works
    // across a stream restart, even when this reader held the last handle.
    bool open(const wchar_t* mapping=name) {
        if (view) return true;
        file=OpenFileMappingW(FILE_MAP_READ,FALSE,mapping);
        if (!file) return false;
        view=static_cast<const uint32_t*>(MapViewOfFile(file,FILE_MAP_READ,0,0,sizeof(Snapshot)));
        if (!view) {
            CloseHandle(file);
            file=nullptr;
        }
        return view!=nullptr;
    }

    // Only an overlapping write sets busy. A consumer may skip that frame,
    // but must still expire its last snapshot after 150 ms (90 ms for gaze).
    // A cleared or stale snapshot returns empty with busy=false.
    std::optional<Snapshot> poll(bool* busy=nullptr) const {
        if (busy) *busy=false;
        if (!view) return {};
        auto load=[&](size_t i) {
            return std::atomic_ref<const uint32_t>(view[i]).load(std::memory_order_acquire);
        };
        std::array<uint32_t,sizeof(Snapshot)/4> words;
        for (int attempt=0;attempt<3;++attempt) {
            words[0]=load(0);
            if (words[0]&1u) { YieldProcessor(); continue; }
            for (size_t i=1;i<words.size();++i) words[i]=load(i);
            if (load(0)!=words[0]) continue;
            auto s=std::bit_cast<Snapshot>(words);
            const auto age=GetTickCount64()-s.tick_ms;
            if (s.signature!=magic || s.version!=1 || s.size!=sizeof(s) ||
                !s.pid || !(s.flags&head_valid) || !s.pose_id || !s.sample_ns || age>150) return {};
            if (!s.gaze_ns || age>90) s.flags&=~gaze_valid;
            return s;
        }
        if (busy) *busy=true;
        return {};
    }
};
} // namespace psvrp::hands
