#pragma once
#include <algorithm>
#include <cstdint>

namespace pacing {
enum class Mode { Original, Deadline, Carry, Balanced };
enum class Trial { None, Timing, Pairs, Threshold, Layers, LayersReverse };
constexpr bool layerTrial(Trial t) {
    return t==Trial::Layers || t==Trial::LayersReverse;
}
// Full dual outside the diagnostic interval, including the warmup and tail.
constexpr int layerProfile(Trial t,int segment) {
    constexpr int order[]{2,0,4,1,5,3,1,3,5,0,2,4};
    if (!layerTrial(t) || segment<0 || segment>=12) return 2;
    return order[t==Trial::LayersReverse ? 11-segment : segment];
}
constexpr int64_t standardWindowNs=5000000;
constexpr int64_t tightWindowNs=2000000;

constexpr Mode defaultMode(bool narrowAtlas,int fps) {
    return narrowAtlas && fps==90 ? Mode::Balanced : Mode::Original;
}

// Each method is exercised twice within one uninterrupted 90 Hz stream.
// Use wall time, not the number of fresh frames, to avoid length bias.
constexpr int block(int64_t elapsedNs) {
    constexpr int64_t second=1000000000;
    if (elapsedNs<12*second || elapsedNs>=108*second) return -1;
    return int((elapsedNs-12*second)/(16*second));
}
constexpr Mode mode(int block) {
    constexpr Mode order[]{Mode::Original,Mode::Deadline,Mode::Carry,
                           Mode::Deadline,Mode::Carry,Mode::Original};
    return block>=0 && block<6 ? order[block] : Mode::Original;
}
// Second comparison. ABBA BAAB gives each policy the same mean time
// in the run and includes both short and uninterrupted 14 s periods.
constexpr int pairBlock(int64_t elapsedNs) {
    constexpr int64_t second=1000000000;
    if (elapsedNs<10*second || elapsedNs>=66*second) return -1;
    return int((elapsedNs-10*second)/(7*second));
}
constexpr Mode pairMode(int block) {
    return block==1 || block==2 || block==4 || block==7 ? Mode::Balanced : Mode::Original;
}
// Same queue and deadline for both thresholds. Switching only the age
// comparison avoids dropping a prefetched frame at a segment boundary.
constexpr int trialBlock(Trial trial,int64_t elapsedNs) {
    if (trial==Trial::Timing) return block(elapsedNs);
    if (trial==Trial::Pairs) return pairBlock(elapsedNs);
    if ((trial!=Trial::Threshold && !layerTrial(trial)) ||
        elapsedNs<12000000000LL || elapsedNs>=132000000000LL) return -1;
    return int((elapsedNs-12000000000LL)/10000000000LL);
}
constexpr Mode trialMode(Trial trial,int segment,Mode normal) {
    if (segment<0) return normal;
    if (trial==Trial::Timing) return mode(segment);
    if (trial==Trial::Pairs) return pairMode(segment);
    return normal;
}
constexpr int64_t windowNs(Trial trial,int segment) {
    constexpr bool tight[]{false,true,true,false,true,false,false,true,false,true,true,false};
    return trial==Trial::Threshold && segment>=0 && segment<12 && tight[segment]
        ? tightWindowNs : standardWindowNs;
}
constexpr int64_t traceDuration(Trial trial) {
    if (trial==Trial::Threshold || layerTrial(trial)) return 134000000000LL;
    return trial==Trial::Pairs ? 68000000000LL : 120000000000LL;
}
// Keep both only at the edge where selecting the just-arrived image can
// force a repeat on the next vsync. Do not retain stale or stalled pairs.
constexpr bool keepPair(int64_t older,int64_t latest,int64_t now,int64_t window=standardWindowNs) {
    return older<=latest && latest<=now && now-latest<window && now-older<22000000;
}
constexpr int64_t balancedDeadline(int64_t start,int64_t cutoff) {
    // In addition to the existing 1.5 refresh periods, leave 0.75ms for
    // CPU work after sampling. No retry for unfocused or pending frames.
    return cutoff>0 ? std::min<int64_t>(cutoff-750000,start+6000000) : 0;
}
constexpr int64_t deadline(int64_t start,int64_t cutoff,int retryUs) {
    return std::min(cutoff,start+int64_t(retryUs)*1000);
}
// Avoid blindly switching to FIFO. At most two released metadata entries
// at the decision point (including the picture being selected).
constexpr bool next(Mode mode,int pending) {
    return mode==Mode::Carry && pending>0 && pending<=2;
}
struct Pick {
    Mode mode{};
    int64_t pairWindowNs=standardWindowNs;
    int64_t start{},deadline{},acquired{},ptsUs{};
    int64_t pairArrived{};
    int64_t gpuTag{},gpuNs{};
    int queued=-1;
    bool carried{},empty{},retried{},unsignalled{},next{};
};
} // namespace pacing
