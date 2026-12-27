#pragma once

// Single-header read-only client. MSVC C++20, Windows x64. No VR SDK needed.
#include <windows.h>
#include <array>
#include <atomic>
#include <bit>
#include <cstddef>
#include <cstdint>
#include <optional>

namespace psvrp::inputs {
using std::uint32_t;
using std::uint64_t;
inline constexpr wchar_t name[]=L"Local\\PSVRP_Pro_Inputs_1";
inline constexpr uint32_t magic=0x314e4950; // PIN1
inline constexpr uint32_t head_valid=1, gaze_valid=2;

struct Snapshot {
    uint32_t sequence, signature, version, size;
    uint32_t pid, flags;
    uint64_t tick_ms, pose_id, pose_ns;
    float position[3], rotation[4], ipd_m;
    uint64_t gaze_ns;
    float gaze_rotation[4], gaze_in_head[3];
    uint32_t reserved[3];
};
static_assert(sizeof(Snapshot)==128 && offsetof(Snapshot,pose_ns)==40 &&
              offsetof(Snapshot,gaze_ns)==80 && offsetof(Snapshot,gaze_in_head)==104);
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

    // Safe to retry before the first session. An existing view remains usable
    // when the writer leaves and a later core reopens the named mapping.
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

    std::optional<Snapshot> poll() const {
        if (!view) return {};
        auto load=[&](size_t i) {
            return std::atomic_ref<const uint32_t>(view[i]).load(std::memory_order_acquire);
        };
        std::array<uint32_t,sizeof(Snapshot)/4> words;
        for (int attempt=0;attempt<3;++attempt) {
            words[0]=load(0);
            if (words[0]&1u) continue;
            for (size_t i=1;i<words.size();++i) words[i]=load(i);
            if (load(0)!=words[0]) continue;
            auto s=std::bit_cast<Snapshot>(words);
            const auto age=GetTickCount64()-s.tick_ms;
            if (s.signature!=magic || s.version!=1 || s.size!=sizeof(s) ||
                !s.pid || !(s.flags&head_valid) || age>250) return {};
            if (!s.gaze_ns || age>90) s.flags&=~gaze_valid;
            return s;
        }
        return {};
    }
};
} // namespace psvrp::inputs
