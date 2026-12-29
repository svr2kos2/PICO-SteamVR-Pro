#pragma once
#include "psvrp_hands.h"
#include "psvrp_routes.h"

namespace psvrp::fusion {
// Both drivers run in the same vrserver. Only pass a borrowed, matched
// sample during the HMD publication pulse, never a driver object or handle.
using Pulse = unsigned (*)(const hands::Snapshot*, const routes::Snapshot*, uint64_t, int);
inline constexpr int query=-2, unchanged=-1;
// Normal pulses return two source bytes. Either ordinary hand may need a
// Dashboard command from the proxy in a mixed session. Pack those above the
// source bytes only for the private call, never in public PVR1.
struct LaserControl {
    bool managed=false,claim=false;
    uint32_t capture=0;
    bool owner=false,settling=false,trigger=false,menu=false;
    bool handoff=false; // Ordinary hands never switch from a physical controller.
    unsigned pack(int side) const {
        return managed ? (4u | (claim?8u:0u) | (owner?16u:0u) | (settling?32u:0u) |
                          (menu?64u:0u) | capture)<<(16+8*side) : 0;
    }
    static LaserControl unpack(unsigned word,int side) {
        const unsigned value=word>>(16+8*side);
        return {bool(value&4),bool(value&8),value&3u,bool(value&16),bool(value&32),false,bool(value&64)};
    }
};
enum Source : unsigned { Pending, Optical, Physical, Untracked, ButtonsOnly, Fallback };
inline unsigned fallback(unsigned sides) {
    return ((sides&1)?Fallback:0u) | ((sides&2)?(Fallback<<8):0u);
}
} // namespace psvrp::fusion
