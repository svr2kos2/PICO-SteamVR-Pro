#pragma once

// PRT1 is private to the core and SteamVR driver. It contains component
// declarations and current values only. No module code runs in vrserver.
#include <windows.h>
#include <array>
#include <atomic>
#include <bit>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <optional>
#include <string_view>

namespace psvrp::routes {
using std::uint32_t;
using std::uint64_t;
inline constexpr wchar_t name[]=L"Local\\PSVRP_Pro_Routes_1";
inline constexpr uint32_t magic=0x31545250; // PRT1
inline constexpr uint32_t capacity=96;
enum Device : uint32_t { Hmd, Left, Right };
enum Kind : uint32_t { Button=1, Trigger, Joystick, Trackpad, Pose, PinchStick, PinchTrigger };
enum Capture : uint32_t { Index=1, Lock=2 };

struct Slot {
    char path[48]; // NUL-terminated component name, without /input/ or /pose/.
    uint32_t device, kind, flags, active;
    float values[8]; // Pose: absolute xyz (metres), xyzw in PHN1 tracking space.

    bool valid() const {
        const auto n=strnlen_s(path,sizeof(path));
        const std::string_view key(path,n);
        if (kind==PinchStick || kind==PinchTrigger)
            return (device==Left || device==Right) && !flags &&
                (key=="psvrp_index_pinch" || key=="psvrp_middle_pinch" ||
                 key=="psvrp_ring_pinch" || key=="psvrp_little_pinch");
        if (n==sizeof(path) || n<=6 || !key.starts_with("psvrp_") ||
            key.find_first_not_of("abcdefghijklmnopqrstuvwxyz0123456789_")!=key.npos ||
            key=="psvrp_claim" || key=="psvrp_gaze" || key=="psvrp_optical" ||
            key=="psvrp_held" || key=="psvrp_index_pinch" || key=="psvrp_middle_pinch" ||
            key=="psvrp_ring_pinch" || key=="psvrp_little_pinch" || key=="psvrp_ai" || key=="psvrp_crown" || key=="psvrp_turn" ||
            key=="psvrp_volume_up" || key=="psvrp_volume_down") return false;
        return device<=Right && kind>=Button && kind<=Pose &&
            (!flags || (kind==Button && device!=Hmd && (flags==Index || flags==Lock)));
    }
    bool pressed() const { return active==1 && values[0]==1; }
};
struct Snapshot {
    uint32_t sequence, signature, version, size, count;
    uint8_t pinches[2],reserved[2]; // Capture bits before Dashboard routing.
    uint64_t pose_id;
    Slot slots[capacity];

    bool validLayout() const {
        if (count>capacity) return false;
        for (uint32_t i=0;i<count;++i) {
            if (!slots[i].valid()) return false;
            for (uint32_t j=0;j<i;++j) {
                if (slots[i].device==slots[j].device && !strcmp(slots[i].path,slots[j].path)) return false;
            }
        }
        return true;
    }
    // Never send a different module's value to an existing SteamVR handle.
    bool matches(const Snapshot& layout) const {
        if (count!=layout.count || count>capacity) return false;
        for (uint32_t i=0;i<count;++i)
            if (memcmp(&slots[i],&layout.slots[i],offsetof(Slot,active))) return false;
        return true;
    }
    uint32_t capture(Device hand) const {
        uint32_t result=0;
        for (uint32_t i=0;i<count;++i)
            if (slots[i].device==hand && slots[i].flags && slots[i].pressed()) result|=slots[i].flags;
        return result;
    }
};
static_assert(sizeof(Slot)==96 && offsetof(Slot,active)==60 && offsetof(Slot,values)==64);
static_assert(sizeof(Snapshot)==9248 && offsetof(Snapshot,pose_id)==24 && offsetof(Snapshot,slots)==32);
static_assert(std::atomic_ref<const uint32_t>::is_always_lock_free);

class Reader {
    const uint32_t* view=nullptr;
public:
    Reader()=default;
    Reader(const Reader&)=delete;
    Reader& operator=(const Reader&)=delete;
    ~Reader() { if (view) UnmapViewOfFile(view); }

    bool open(const wchar_t* mapping=name) {
        if (view) return true;
        const auto file=OpenFileMappingW(FILE_MAP_READ,FALSE,mapping);
        if (!file) return false;
        view=static_cast<const uint32_t*>(MapViewOfFile(file,FILE_MAP_READ,0,0,sizeof(Snapshot)));
        CloseHandle(file);
        return view!=nullptr;
    }

    // A declaration may precede the first pose. Live samples must additionally
    // match a fresh PHN1 pose_id and the layout frozen on device activation.
    std::optional<Snapshot> poll(bool& busy) const {
        busy=false;
        if (!view) return {};
        auto load=[&](size_t i) {
            return std::atomic_ref<const uint32_t>(view[i]).load(std::memory_order_acquire);
        };
        std::array<uint32_t,sizeof(Snapshot)/4> words{};
        for (int attempt=0;attempt<3;++attempt) {
            words[0]=load(0);
            if (words[0]&1u) { YieldProcessor(); continue; }
            for (size_t i=1;i<8;++i) words[i]=load(i);
            const auto count=words[4];
            if (count<=capacity) {
                const auto end=8+count*(sizeof(Slot)/4);
                for (size_t i=8;i<end;++i) words[i]=load(i);
            }
            if (load(0)!=words[0]) continue;
            if (words[1]!=magic || words[2]!=1 || words[3]!=sizeof(Snapshot) || count>capacity) return {};
            return std::bit_cast<Snapshot>(words);
        }
        busy=true;
        return {};
    }
};
} // namespace psvrp::routes
