#pragma once
#include <openvr.h>
#include "../../native/include/psvrp_alignment.h"
#include "../../native/lighthouse-proxy/alignment.h"
#include <chrono>
#include <string_view>
#include <thread>
#include <utility>

namespace psvrp::alignment {
using namespace vr;
using Poses=std::array<TrackedDevicePose_t,k_unMaxTrackedDeviceCount>;

inline Matrix matrix(const HmdMatrix34_t& value) {
    Matrix m{};
    for (int i=0;i<3;++i) for (int j=0;j<4;++j) m[i][j]=value.m[i][j];
    requireRigid(m);
    return m;
}

inline Matrix tracked(const TrackedDevicePose_t& p) {
    if (!p.bDeviceIsConnected) throw std::runtime_error("device disconnected");
    if (!p.bPoseIsValid || p.eTrackingResult!=TrackingResult_Running_OK)
        throw TransientSample("missing or invalid SteamVR pose");
    return matrix(p.mDeviceToAbsoluteTracking);
}

inline std::string property(IVRSystem& system,uint32_t id,ETrackedDeviceProperty prop) {
    char value[k_unMaxPropertyStringSize]{};
    ETrackedPropertyError err{};
    system.GetStringTrackedDeviceProperty(id,prop,value,sizeof(value),&err);
    if (err!=TrackedProp_Success || !*value) throw std::runtime_error("missing device identity");
    return value;
}

struct Station {
    std::string serial;
    Matrix pose;
    uint32_t slot{};
};

struct StationState {
    std::string serial;
    bool connected,valid;
    std::optional<Matrix> standing; // Display only, never saved as a driver pose.
};

// The raw controller remains independently observable when SteamVR is
// publishing the optical palm on the same persistent slot.
inline std::optional<Matrix> upstreamPose(const std::optional<Sample>& sample,uint64_t now) {
    if (!sample || !sample->valid || !sample->sequence || now-sample->tick>48) return {};
    try {
        auto pose=compose(fromPose(sample->world),compose(fromPose(sample->body),fromPose(sample->head)));
        requireRigid(pose);
        return pose;
    } catch (const std::runtime_error&) { return {}; }
}
inline std::optional<Matrix> livePose(const std::optional<Sample>& sample,
                                      const TrackedDevicePose_t& runtime,uint64_t now) {
    try { tracked(runtime); } catch (const std::runtime_error&) { return {}; }
    return upstreamPose(sample,now);
}

struct CalibrationTarget {
    std::string serial;
    bool tracker;
    std::string role;
    std::optional<Matrix> pose;
    uint32_t slot;
    std::optional<Matrix> display; // Runtime readback with Standing removed.
    bool fused=false;
    bool physicalDisplay=true;
};

struct Roster {
    uint64_t universe{},mask{};
    std::vector<std::string> serials;
    std::vector<Station> stations;
    size_t onlineStations=0;
    std::vector<StationState> stationStates;
    uint64_t stationMask{};
    std::optional<Matrix> total;
    std::optional<Matrix> head;
    std::vector<CalibrationTarget> targets;

    // Controllers and trackers identify the session. The set of visible
    // station models can change independently without restarting alignment.
    bool operator==(const Roster& other) const {
        return universe==other.universe && mask==other.mask && serials==other.serials;
    }
    uint32_t stationSlot(std::string_view serial) const {
        // Only addStation's validated, connected physical references qualify.
        for (const auto& s:stations)
            if (s.serial==serial) return s.slot;
        return 0;
    }
    void noteUniverse(uint64_t id) {
        if (id<=1) return;
        if (universe && universe!=id)
            throw std::runtime_error("设备所在的 Lighthouse 房间不一致");
        universe=id;
    }
    void addDevice(uint32_t id,const std::string& serial,ETrackedDeviceClass type,ETrackedControllerRole role,
                   bool selected,const std::optional<Sample>& sample,const TrackedDevicePose_t& runtime,uint64_t now,
                   bool fused=false) {
        const bool tracker=type==TrackedDeviceClass_GenericTracker;
        if (!id || id>=k_unMaxTrackedDeviceCount || (!tracker && type!=TrackedDeviceClass_Controller)) return;
        // Preserve the lease roster even if a device cannot be sampled.
        mask|=uint64_t{1}<<id;
        serials.push_back(serial);
        if (serial.empty() || serial==originSerial || serial=="PSVRP-PRO-HMD-1" ||
            !std::all_of(serial.begin(),serial.end(),[](unsigned char c){return c>32 && c<127;})) return;
        if (std::count(serials.begin(),serials.end(),serial)>1) {
            std::erase_if(targets,[&](const auto& t){return t.serial==serial;});
            return;
        }
        const char* side=role==TrackedControllerRole_LeftHand ? "left" :
                         role==TrackedControllerRole_RightHand ? "right" : "";
        targets.push_back({serial,tracker,tracker ? "" : side,{},id,{},fused,selected});
        if (head) targets.back().pose=fused ? upstreamPose(sample,now) : livePose(sample,runtime,now);
    }
    // A moving Standing reference or an unverified HMD invalidates only
    // the display readback. Neither affects the raw pose or the lease.
    void readDisplays(const Poses& runtime,const HmdMatrix34_t& before,const HmdMatrix34_t& after,uint64_t elapsed) {
        total.reset();
        for (auto& t:targets) t.display.reset();
        if (!head || elapsed>32) return;
        Matrix picoFromStanding;
        try {
            const auto standing=matrix(before);
            if (!closePose(standing,matrix(after),.0005,.03)) return;
            Frame{standing,*head,{}}.validate(tracked(runtime[0]));
            picoFromStanding=inverse(standing);
        } catch (const std::runtime_error&) { return; }
        // Every located physical base must agree on the same rigid map.
        // A mixed frame during device discovery or recalibration is unknown.
        try {
            for (const auto& s:stations) {
                auto display=compose(picoFromStanding,tracked(runtime[s.slot]));
                auto measured=compose(display,inverse(s.pose));
                requireRigid(measured);
                if (total && !closePose(*total,measured,.002,.08)) {
                    total.reset();
                    break;
                }
                total=measured;
            }
        } catch (const std::runtime_error&) { total.reset(); }
        for (auto& t:targets) {
            if (!t.pose || !t.physicalDisplay) continue;
            try {
                auto m=compose(picoFromStanding,tracked(runtime[t.slot]));
                requireRigid(m);
                t.display=m;
            } catch (const std::runtime_error&) { continue; }
        }
    }
    // The UI can also show registrations with no current pose. These must
    // never supply a universe ID, authorize a write or enter the saved map.
    StationState* noteStation(const std::string& serial,bool connected) {
        if (serial.empty() || serial==originSerial ||
            !std::all_of(serial.begin(),serial.end(),[](unsigned char c){return c>=32 && c<127;}))
            return nullptr;
        for (auto& state:stationStates) {
            if (state.serial==serial) {
                state.connected|=connected;
                return &state;
            }
        }
        stationStates.push_back({serial,connected,false,{}});
        return &stationStates.back();
    }
    void addStation(uint32_t id,std::string serial,const Sample& sample,const TrackedDevicePose_t& runtime={}) {
        // OpenHouse can report a seen but not yet located reference.
        // A connected station is online even without a usable room pose.
        if (!id || id>=k_unMaxTrackedDeviceCount || serial.empty() || serial==originSerial) return;
        ++onlineStations;
        auto* state=noteStation(serial,true);
        // OpenHouse only republishes a static base on a change, including
        // disconnection. An old timestamp is expected, unlike tracked hands.
        // Only trust the latest valid upstream slot in this running proxy.
        if (!state || !sample.valid || !sample.sequence) return;
        Matrix pose;
        try {
            pose=compose(fromPose(sample.world),compose(fromPose(sample.body),fromPose(sample.head)));
            requireRigid(pose);
        } catch (const std::runtime_error&) { return; }
        if (std::any_of(stations.begin(),stations.end(),[&](const auto& s){return s.serial==serial;}))
            throw std::runtime_error("基站序列号重复，无法确认 Lighthouse 房间");
        stations.push_back({std::move(serial),pose,id});
        state->valid=true;
        stationMask|=uint64_t{1}<<id;
        // A station may be waiting for its first SteamVR update. A missing
        // readback must never replace or invalidate the upstream observation.
        if (runtime.bDeviceIsConnected && runtime.bPoseIsValid && runtime.eTrackingResult==TrackingResult_Running_OK) {
            try { state->standing=matrix(runtime.mDeviceToAbsoluteTracking); }
            catch (const std::runtime_error&) { state->standing.reset(); }
        }
    }
};

class Observer {
    IVRSystem& system;
    Reader reader;
    std::array<uint64_t,k_unMaxTrackedDeviceCount> sequences{};
    struct Repeat {};
    void events() {
        VREvent_t event{};
        while (system.PollNextEvent(&event,sizeof(event))) {
            if (event.eventType==VREvent_Quit) {
                system.AcknowledgeQuit_Exiting();
                throw std::runtime_error("SteamVR 正在退出");
            }
        }
    }
    Frame readFrame() {
        events();
        const auto start=GetTickCount64();
        auto pending=sequences;
        auto upstream=[&](uint32_t id,const Sample& s) {
            if (!s.valid) throw TransientSample("invalid upstream tracking");
            if (GetTickCount64()-s.tick>48) throw TransientSample("stale upstream pose");
            if (s.sequence<sequences[id]) throw std::runtime_error("upstream restarted");
            if (s.sequence==sequences[id]) throw Repeat{};
            pending[id]=s.sequence;
            return compose(fromPose(s.world),compose(fromPose(s.body),fromPose(s.head)));
        };
        const auto standing=matrix(system.GetRawZeroPoseToStandingAbsoluteTrackingPose());
        Poses poses{};
        system.GetDeviceToAbsoluteTrackingPose(TrackingUniverseStanding,0,poses.data(),k_unMaxTrackedDeviceCount);
        if (property(system,0,Prop_SerialNumber_String)!="PSVRP-PRO-HMD-1")
            throw std::runtime_error("no matching PSVRP headset");
        Frame frame{standing,identity,{}};
        const auto hmd=reader.read(0);
        if (!hmd) throw TransientSample("no new upstream pose");
        frame.head=upstream(0,*hmd);
        for (uint32_t i=1;i<poses.size();++i) {
            const auto type=system.GetTrackedDeviceClass(i);
            if (type!=TrackedDeviceClass_Controller && type!=TrackedDeviceClass_GenericTracker) continue;
            // Never compare an optical palm to an upstream Index pose.
            if (reader.fused(i) && !reader.selected(i)) continue;
            const auto sample=reader.read(i);
            if (!sample) {
                if (reader.published(i)) throw TransientSample("no new upstream pose");
                if (poses[i].bDeviceIsConnected && property(system,i,Prop_TrackingSystemName_String)=="lighthouse")
                    throw std::runtime_error("Lighthouse device missing from proxy");
                continue;
            }
            if (!poses[i].bDeviceIsConnected && !sample->valid) continue;
            frame.devices.push_back({property(system,i,Prop_SerialNumber_String),upstream(i,*sample),
                compose(inverse(standing),tracked(poses[i]))});
        }
        if (!closePose(standing,matrix(system.GetRawZeroPoseToStandingAbsoluteTrackingPose()),.0005,.03))
            throw std::runtime_error("Standing changed during comparison");
        if (GetTickCount64()-start>32) throw TransientSample("slow sample");
        frame.validate(tracked(poses[0]));
        sequences=pending;
        return frame;
    }
    Frame observe() {
        // Independent device clocks may straddle the polling interval. Discard
        // the entire pair and resample both sides, never count a pose twice.
        const auto deadline=std::chrono::steady_clock::now()+std::chrono::milliseconds(32);
        for (;;) {
            try { return readFrame(); }
            catch (const Repeat&) {
                if (std::chrono::steady_clock::now()>=deadline)
                    throw TransientSample("no new upstream pose");
                std::this_thread::sleep_for(std::chrono::milliseconds(2));
            }
        }
    }
public:
    Observer(IVRSystem& vr,uint32_t pid):system(vr) {
        if (!reader.open(pid)) throw std::runtime_error("no probe for this vrserver PID");
    }
    Roster roster() {
        events();
        if (!reader.connected() || property(system,0,Prop_SerialNumber_String)!="PSVRP-PRO-HMD-1")
            throw std::runtime_error("当前串流未连接对齐代理");
        Roster result;
        bool unresolved=false;
        // Bracket a single runtime read and the matching upstream samples
        // before any of the per-device property calls. Exclude fusion handoffs.
        std::array<bool,k_unMaxTrackedDeviceCount> optical{};
        for (uint32_t i=1;i<optical.size();++i) optical[i]=reader.fused(i) && !reader.selected(i);
        Poses effective{};
        std::array<std::optional<Sample>,k_unMaxTrackedDeviceCount> samples{};
        const auto start=GetTickCount64();
        const auto before=system.GetRawZeroPoseToStandingAbsoluteTrackingPose();
        system.GetDeviceToAbsoluteTrackingPose(TrackingUniverseStanding,0,effective.data(),k_unMaxTrackedDeviceCount);
        for (uint32_t i=0;i<samples.size();++i) samples[i]=reader.read(i);
        const auto after=system.GetRawZeroPoseToStandingAbsoluteTrackingPose();
        const auto now=GetTickCount64();
        result.head=livePose(samples[0],effective[0],now);
        for (uint32_t i=1;i<k_unMaxTrackedDeviceCount;++i) {
            auto type=system.GetTrackedDeviceClass(i);
            const bool station=type==TrackedDeviceClass_TrackingReference;
            if (!station && type!=TrackedDeviceClass_Controller && type!=TrackedDeviceClass_GenericTracker)
                continue;
            const bool connected=system.IsTrackedDeviceConnected(i);
            const bool published=reader.published(i);
            ETrackedPropertyError error{};
            if (station) {
                // A newly registered device may not have published even an
                // invalid pose yet. Ignore other vendors' references.
                if (!published) {
                    char tracking[k_unMaxPropertyStringSize]{};
                    system.GetStringTrackedDeviceProperty(i,Prop_TrackingSystemName_String,tracking,sizeof(tracking),&error);
                    if (error!=TrackedProp_Success || std::string_view(tracking)!="lighthouse") continue;
                }
                char serial[k_unMaxPropertyStringSize]{};
                system.GetStringTrackedDeviceProperty(i,Prop_SerialNumber_String,serial,sizeof(serial),&error);
                if (error!=TrackedProp_Success || !serial[0] || std::string_view(serial)==originSerial) continue;
                if (!connected || !published) {
                    result.noteStation(serial,connected);
                    continue;
                }
                const auto id=system.GetUint64TrackedDeviceProperty(i,Prop_CurrentUniverseId_Uint64,&error);
                if (error==TrackedProp_Success) result.noteUniverse(id);
                result.addStation(i,serial,samples[i].value_or(Sample{}),effective[i]);
                continue;
            }
            if (!connected) continue;
            const bool fused=reader.fused(i);
            if (fused && !reader.physical(i)) continue;
            if (!published) {
                if (property(system,i,Prop_TrackingSystemName_String)=="lighthouse") unresolved=true;
                continue;
            }
            const auto id=system.GetUint64TrackedDeviceProperty(i,Prop_CurrentUniverseId_Uint64,&error);
            if (error==TrackedProp_Success && id>1) result.noteUniverse(id);
            else unresolved=true;
            const auto serial=property(system,i,Prop_SerialNumber_String);
            const auto role=system.GetControllerRoleForTrackedDeviceIndex(i);
            const bool selected=!optical[i] && (!fused || reader.selected(i));
            result.addDevice(i,serial,type,role,selected,samples[i],effective[i],now,fused);
        }
        result.readDisplays(effective,before,after,now-start);
        // An origin can be read without a resolved physical room. A station
        // alone cannot authorize a write to a still-unidentified controller.
        if (unresolved) result.universe=0;
        return result;
    }
    Frame capture() {
        // Standalone diagnostic only. It estimates an unknown transform
        // and still needs a static window to avoid skewing the estimate.
        auto first=observe(),middle=first;
        for (int i=1;i<=16;++i) {
            std::this_thread::sleep_for(std::chrono::milliseconds(35));
            auto next=observe();
            first.checkStatic(next);
            if (i==8) middle=next;
        }
        return middle;
    }
};
} // namespace psvrp::alignment
