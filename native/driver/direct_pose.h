#pragma once
#include "channel.h"
#include <openvr_driver.h>
#include <DirectXMath.h>
#include <array>
#include <mutex>

namespace pvr {

struct PublishedPose : Pose {
    uint64_t publishedQpc = 0, receivedQpc = 0, epoch = 0;
    uint64_t pulse{};
};

inline bool currentSource(pvr1::Header& channel,const PublishedPose& source,
                          const PublishedPose& latest,uint64_t now) noexcept {
    return source.epoch==latest.epoch && fresh(source,now) && fresh(latest,now) && !poseCleared(channel);
}

// POS1 and SteamVR both run near 90 Hz, with independent phases. Catch
// both samples when they straddle a publication boundary. After one repeat,
// a two-period step also puts the stream back on schedule.
struct PosePair {
    pvr1::Sample older{}, newest{};
    void observe(const pvr1::Sample& item) noexcept {
        if (item.pose.id!=newest.pose.id)
            older=item.pose.id>newest.pose.id ? newest : pvr1::Sample{};
        newest=item;
    }
    bool carry(uint64_t previous,uint64_t now,uint64_t frequency,bool repeated=false) const noexcept {
        if (!previous || older.pose.id<=previous || newest.pose.id<=older.pose.id) return false;
        const auto step=older.pose.id-previous;
        return (step==1 || (repeated && step==2)) && newest.pose.id-older.pose.id==1 &&
               older.arrival_qpc && older.arrival_qpc<=newest.arrival_qpc &&
               newest.arrival_qpc<=now && now-newest.arrival_qpc<frequency/refresh &&
               now-older.arrival_qpc<2*frequency/refresh;
    }
};

// SteamVR can submit the first game frame with an older pose than its
// preceding empty scene. PVR1 carries the source POS1 ID, not sample_ns.
// The core uses that ID to restore the headset timestamp. Never substitute
// a newer pose for an older image. Only successful enqueues advance the ID.
class DirectPoseOrder {
    uint64_t epoch = 0, last = 0;
public:
    bool regresses(const PublishedPose &source) const noexcept {
        return source.epoch == epoch && source.id < last;
    }
    void enqueued(const PublishedPose &source) noexcept {
        epoch = source.epoch;
        last = source.id;
    }
    uint64_t lastId() const noexcept { return last; }
};

// SubmitLayer gives a device-to-raw transform. DirectXMath uses row vectors,
// so transpose only the rotation. Reject scale, shear and reflected matrices
// by checking the normalized quaternion against the input before writing out.
inline bool poseFromMatrix(const vr::HmdMatrix34_t &raw, Pose &out) {
    using namespace DirectX;
    const auto &m = raw.m;
    for (const auto &row : m) {
        if (!(std::abs(row[3]) <= 10000.f)) return false;
        for (int i=0; i<3; ++i) if (!(std::abs(row[i]) <= 1.00002f)) return false;
    }
    const auto r = XMMatrixSet(m[0][0],m[1][0],m[2][0],0,
                               m[0][1],m[1][1],m[2][1],0,
                               m[0][2],m[1][2],m[2][2],0, 0,0,0,1);
    const auto q = XMQuaternionNormalize(XMQuaternionRotationMatrix(r));
    const auto check = XMMatrixRotationQuaternion(q);
    for (int i=0; i<3; ++i)
        if (!XMVector3NearEqual(r.r[i], check.r[i], XMVectorReplicate(2e-5f))) return false;
    XMFLOAT4 xyzw;
    XMStoreFloat4(&xyzw, q);
    for (int i=0; i<3; ++i) out.xyz[i] = m[i][3];
    std::memcpy(out.xyzw, &xyzw, sizeof(out.xyzw));
    return true;
}

class DirectPoseHistory {
    mutable std::mutex lock;
    std::array<PublishedPose, 128> history{};
    size_t next = 0, count = 0;
public:
    void clear() {
        std::lock_guard<std::mutex> guard(lock);
        next = count = 0;
    }

    void push(const PublishedPose &p) {
        float norm = 0;
        for (float q : p.xyzw) norm += q*q;
        if (!(std::abs(norm-1.f) <= 1e-5f)) return;
        for (float x : p.xyz) if (!(std::abs(x) <= 10000.f)) return;
        std::lock_guard<std::mutex> guard(lock);
        if (count && p.epoch != history[(next+history.size()-1)%history.size()].epoch)
            count = 0;
        // Duplicate samples are valid during refresh intervals with no new pose.
        history[next] = p;
        next = (next+1)%history.size();
        if (count < history.size()) ++count;
    }

    bool match(const vr::HmdMatrix34_t &raw, PublishedPose &out) const {
        Pose query{};
        if (!poseFromMatrix(raw, query)) return false;
        std::lock_guard<std::mutex> guard(lock);
        // Bound both errors independently to about 10 um and 10 urad.
        // Quaternion chord length is half the angle for such small rotations.
        double best = 2.1e-10;
        const PublishedPose *found = nullptr;
        for (size_t i=0; i<count; ++i) {
            const auto &p = history[(next+history.size()-1-i)%history.size()];
            double position = 0, rotation = 0, dot = 0;
            for (int j=0; j<3; ++j) {
                const double d = query.xyz[j] - p.xyz[j];
                position += d*d;
            }
            if (position > 1e-10) continue;
            for (int j=0; j<4; ++j) dot += query.xyzw[j]*p.xyzw[j];
            for (int j=0; j<4; ++j) {
                const double d = query.xyzw[j] - (dot < 0 ? -p.xyzw[j] : p.xyzw[j]);
                rotation += 4*d*d;
            }
            if (rotation <= 1e-10 && position+rotation < best) {
                best = position+rotation;
                found = &p; // Keep the newest publication on exact ties.
            }
        }
        if (!found) return false;
        out = *found;
        return true;
    }
};

} // namespace pvr
