#pragma once

#include <openvr.h>
#include "../driver/focus.h"
#include <memory>
#include <stdexcept>

namespace vrs {
struct Gaze {
    // PVS9 top-left coordinates. Each focus box spans one quarter of each axis.
    struct Origin { float x=.375f, y=.375f; };
    Origin eye[2]{};
    bool valid{};
    uint32_t ageMs=UINT32_MAX; // PC arrival age, not sensor-to-photon latency.
    uint64_t ns{};
};

class GazeReader {
    std::unique_ptr<void,decltype(&UnmapViewOfFile)> view{nullptr,UnmapViewOfFile};
    pvr::StereoProjection optics{};

    // pvr1 uses atomic_ref for loads. The OS mapping is strictly read-only.
    pvr1::Layout& slot() const { return *static_cast<pvr1::Layout*>(view.get()); }
public:
    explicit GazeReader(DWORD expectedOwner) {
        std::unique_ptr<void,decltype(&CloseHandle)> file(
            OpenFileMappingW(FILE_MAP_READ,FALSE,pvr1::mapping_name),CloseHandle);
        if (!file) throw std::runtime_error("No PSVRP gaze mapping");
        view.reset(MapViewOfFile(file.get(),FILE_MAP_READ,0,0,sizeof(pvr1::Layout)));
        if (!view) throw std::runtime_error("Cannot map PSVRP gaze data");
        auto& s=slot();
        if (!expectedOwner || !pvr1::configured(s) ||
            pvr1::Atomic(s.applied.tag).load(std::memory_order_acquire)!=pvr1::xrf1 ||
            s.owner!=expectedOwner || !pvr1::valid_eyes(s.applied.eyes))
            throw std::runtime_error("PSVRP session changed or invalid optics");
        optics=pvr::StereoProjection::from(s.applied.eyes);
    }

    pvr1::VideoConfig video() const { return pvr1::video_config(slot()); }

    Gaze read() const {
        if (!video().eyeTracking()) return {};
        auto& s=slot();
        auto& words=s.header.gaze;
        const auto seq=pvr1::Atomic(words[0]).load(std::memory_order_acquire);
        const auto tick=pvr1::Atomic(words[1]).load(std::memory_order_acquire);
        const auto sample=pvr1::read_pose(s);
        const auto now=GetTickCount64();
        if (!sample || !pvr1::fresh(*sample,now)) return {};

        // Gaze is in raw tracking space, not the app's standing universe.
        // The encoder samples again at submission and may have newer data.
        const auto& v=sample->pose.values;
        const float scale=1.f/std::sqrt(v[3]*v[3]+v[4]*v[4]+v[5]*v[5]+v[6]*v[6]);
        pvr::Pose head{};
        for (int i=0;i<4;++i) head.xyzw[i]=v[i+3]*scale;
        const auto focus=pvr::captureFocus(s.header,head,optics,uint32_t(now));
        if (!focus.ns || pvr1::Atomic(words[0]).load(std::memory_order_acquire)!=seq) return {};
        Gaze result;
        result.valid=true;
        result.ageMs=uint32_t(now)-tick;
        result.ns=focus.ns;
        for (int i=0;i<2;++i) {
            result.eye[i]={focus.eye[i].x/3840.f,focus.eye[i].y/3552.f};
        }
        return result;
    }
};
} // namespace vrs
