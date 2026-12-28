#pragma once

#include <windows.h>
#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace psvrp::alignment::openhouse {

// Read-only diagnostics. The public v1 room mapping also contains pose
// estimates that are still being learned. Never feed those into alignment.
// https://github.com/YusufOzmen01/openhouse/blob/v1.0.5/include/lh/room_shm.h
struct Base {
    std::string serial;
    bool visible,origin;
    std::optional<double> uncertaintyMm;
};

namespace detail {
struct RoomBase {
    char serial[32];
    int32_t visible,placed,origin,pad;
    double pose[7],sigma;
};
struct Room {
    uint32_t magic,version,seq,pid;
    double beat;
    uint64_t epoch;
    int32_t settled,count;
    char room[64];
    RoomBase bases[16];
};
static_assert(sizeof(RoomBase)==112 && offsetof(RoomBase,sigma)==104);
static_assert(sizeof(Room)==1896 && offsetof(Room,bases)==104 &&
    offsetof(Room,seq)==8 && std::atomic_ref<const uint32_t>::is_always_lock_free);

inline std::vector<Base> decode(const Room& r,uint32_t pid,double now) {
    // The heartbeat is published every 250 ms, even before the room settles.
    if (r.magic!=0x4D52484Cu || r.version!=1 || r.pid!=pid || !pid ||
        !std::isfinite(r.beat) || !std::isfinite(now) || r.beat<=0 || r.beat>now || now-r.beat>1.5 ||
        (r.settled!=0 && r.settled!=1) || r.count<0 || r.count>16) return {};
    std::vector<Base> result;
    for (int i=0;i<r.count;++i) {
        const auto& b=r.bases[i];
        const std::string_view serial(b.serial,12);
        if (b.serial[12] || !serial.starts_with("LHB-") ||
            serial.find_first_not_of("0123456789ABCDEF",4)!=std::string_view::npos ||
            serial=="LHB-00000000" || (b.visible!=0 && b.visible!=1) ||
            (b.placed!=0 && b.placed!=1) || (b.origin!=0 && b.origin!=1) ||
            std::any_of(result.begin(),result.end(),[&](const auto& p){return p.serial==serial;})) return {};
        std::optional<double> mm;
        if (b.placed) {
            if (!std::isfinite(b.sigma*1000.) || b.sigma<0) return {};
            mm=b.origin ? 0. : b.sigma*1000.;
        }
        result.push_back({std::string(serial),b.visible!=0,b.origin!=0,mm});
    }
    return result;
}

inline double now() {
    LARGE_INTEGER counter{},frequency{};
    if (!QueryPerformanceFrequency(&frequency) || !QueryPerformanceCounter(&counter) || !frequency.QuadPart)
        return 0;
    return double(counter.QuadPart)/double(frequency.QuadPart);
}
} // namespace detail

inline std::vector<Base> read(uint32_t pid,const wchar_t* name=L"Local\\openhouse-room",uint64_t universe=0) {
    using detail::Room;
    const HANDLE mapping=OpenFileMappingW(FILE_MAP_READ,FALSE,name);
    if (!mapping) return {};
    const auto* shared=static_cast<const Room*>(MapViewOfFile(mapping,FILE_MAP_READ,0,0,sizeof(Room)));
    CloseHandle(mapping);
    if (!shared) return {};
    // Do not keep the mapping alive across server shutdowns. No waiting or
    // writes in the pose verification path when the optional publisher is busy.
    Room copy{};
    bool stable=false;
    for (int attempt=0;attempt<3;++attempt) {
        std::atomic_ref<const uint32_t> seq(shared->seq);
        const auto before=seq.load(std::memory_order_acquire);
        if (!before || before&1) { YieldProcessor(); continue; }
        std::memcpy(&copy,shared,sizeof(copy));
        std::atomic_thread_fence(std::memory_order_seq_cst);
        if (copy.seq==before && seq.load(std::memory_order_acquire)==before) {
            stable=true;
            break;
        }
    }
    UnmapViewOfFile(shared);
    if (!stable || !pid || copy.pid!=pid) return {};
    if (universe) {
        const auto expected="room-"+std::to_string(universe);
        if (copy.room[expected.size()] || std::string_view(copy.room,expected.size())!=expected)
            return {};
    }
    const HANDLE server=OpenProcess(SYNCHRONIZE,FALSE,pid);
    if (!server) return {};
    const bool alive=WaitForSingleObject(server,0)==WAIT_TIMEOUT;
    CloseHandle(server);
    if (!alive) return {};
    return detail::decode(copy,pid,detail::now());
}

inline std::vector<Base> readRoom(uint32_t pid,uint64_t universe) {
    if (universe<=1) return {};
    return read(pid,L"Local\\openhouse-room",universe);
}

} // namespace psvrp::alignment::openhouse
