#pragma once

// Include after openvr.h (observer) or openvr_driver.h (publishers).
// Diagnostic snapshots only. No commands or calibration state in either map.
#include <windows.h>
#include <atomic>
#include <bit>
#include <cstdint>
#include <cwchar>
#include <optional>

namespace psvrp::alignment {
using std::uint32_t;
using std::uint64_t;
inline constexpr char originSerial[]="PSVRP-LH-ORIGIN-1";

struct Sample {
    uint64_t tick;      // GetTickCount64 at publication, not prediction time.
    uint64_t sequence;  // Per device. Re-reading a slot is not a new sample.
    bool valid;
    double world[7],body[7],head[7]; // Each is tx ty tz qw qx qy qz.
};

namespace detail {
// One writer DLL per map. Both the sequence and payload use atomic words so
// readers need neither write access nor a lock shared with a tracking thread.
struct alignas(64) Slot {
    uint64_t stamp,tick,valid;
    uint64_t world[7],body[7],head[7];
};
struct Layout {
    uint64_t active;
    // A persistent role can remain visible after the real Index is off.
    // Source flags never replace the raw, pre-correction slot below.
    uint64_t fused,physical,selected,reserved[4];
    Slot slots[vr::k_unMaxTrackedDeviceCount];
};
static_assert(sizeof(Slot)==192 && std::atomic_ref<const uint64_t>::is_always_lock_free);
inline uint64_t load(const uint64_t& value) {
    return std::atomic_ref<const uint64_t>(value).load(std::memory_order_acquire);
}

struct Mapping {
    HANDLE file=nullptr;
    Layout* view=nullptr;
    Mapping()=default;
    Mapping(const Mapping&)=delete;
    Mapping& operator=(const Mapping&)=delete;
    ~Mapping() { close(); }
    void close() {
        if (view) UnmapViewOfFile(view);
        if (file) CloseHandle(file);
        view=nullptr;
        file=nullptr;
    }
    bool open(uint32_t pid,bool hmd,bool create) {
        close();
        wchar_t name[80]{};
        swprintf_s(name,L"Local\\PSVRP_Pro_Alignment_1_%u_%ls",pid,hmd?L"HMD":L"LH");
        file=create ? CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,sizeof(Layout),name)
                    : OpenFileMappingW(FILE_MAP_READ,FALSE,name);
        if (!file) return false;
        view=static_cast<Layout*>(MapViewOfFile(file,create?FILE_MAP_WRITE:FILE_MAP_READ,0,0,sizeof(Layout)));
        if (!view) close();
        return view!=nullptr;
    }
};
} // namespace detail

class Reader {
    detail::Mapping hmd,lh;
    bool ready() const {
        return hmd.view && lh.view && detail::load(hmd.view->active) && detail::load(lh.view->active);
    }
public:
    bool connected() const { return ready(); }
    bool fused(uint32_t id) const { return ready() && id<64 && (detail::load(lh.view->fused)&(1ull<<id)); }
    bool physical(uint32_t id) const { return ready() && id<64 && (detail::load(lh.view->physical)&(1ull<<id)); }
    bool selected(uint32_t id) const { return ready() && id<64 && (detail::load(lh.view->selected)&(1ull<<id)); }
    bool open(uint32_t pid) {
        if (pid && hmd.open(pid,true,false) && lh.open(pid,false,false) && ready()) return true;
        hmd.close();
        lh.close();
        return false;
    }
    // A slot currently being updated still belongs to the proxy. A busy
    // seqlock must not be mistaken for a device disconnect during status.
    bool published(uint32_t id) const {
        return ready() && id<vr::k_unMaxTrackedDeviceCount &&
            detail::load((id==vr::k_unTrackedDeviceIndex_Hmd?hmd:lh).view->slots[id].stamp);
    }
    // The observer checks freshness, serial and device class against SteamVR.
    std::optional<Sample> read(uint32_t id) const {
        if (id>=vr::k_unMaxTrackedDeviceCount || !ready()) return {};
        const auto& slot=(id==vr::k_unTrackedDeviceIndex_Hmd?hmd:lh).view->slots[id];
        for (int attempt=0;attempt<3;++attempt) {
            const auto stamp=detail::load(slot.stamp);
            if (!stamp) return {};
            if (stamp&1) { YieldProcessor(); continue; }
            Sample sample{};
            sample.tick=detail::load(slot.tick);
            sample.sequence=stamp/2;
            sample.valid=detail::load(slot.valid)!=0;
            auto copy=[](double* dst,const uint64_t* src) {
                for (int i=0;i<7;++i) dst[i]=std::bit_cast<double>(detail::load(src[i]));
            };
            if (sample.valid) {
                copy(sample.world,slot.world);
                copy(sample.body,slot.body);
                copy(sample.head,slot.head);
            }
            if (detail::load(slot.stamp)==stamp && ready()) return sample;
        }
        return {};
    }
};

#ifdef _OPENVR_DRIVER_API
class Writer {
    // Backend callbacks may overlap. Keep both the writer lock and the counter
    // private to the driver. Never hold the lock across a SteamVR call.
    struct State {
        SRWLOCK lock=SRWLOCK_INIT;
        uint64_t sequence=0;
    } state[vr::k_unMaxTrackedDeviceCount];
    detail::Mapping mapping;
    bool hmd=false;

    static void store(uint64_t& dst,uint64_t value) {
        std::atomic_ref<uint64_t>(dst).store(value,std::memory_order_release);
    }
    static void transform(uint64_t* dst,const double* t,const vr::HmdQuaternion_t& q) {
        const double values[]{t[0],t[1],t[2],q.w,q.x,q.y,q.z};
        for (int i=0;i<7;++i) store(dst[i],std::bit_cast<uint64_t>(values[i]));
    }
    static bool enabled(const wchar_t* name) {
        wchar_t v[2]{};
        return GetEnvironmentVariableW(name,v,2)==1 && v[0]==L'1';
    }
public:
    ~Writer() { close(); }
    // Lifecycle is serialized by Headset::publisher or the backend's Init/Cleanup.
    bool open(bool isHmd) {
        close();
        hmd=isHmd;
        if (!enabled(L"PSVRP_ALIGNMENT_PROBE") || !enabled(L"PSVRP_LIGHTHOUSE_SESSION") ||
            !mapping.open(GetCurrentProcessId(),hmd,true)) return false;
        // An observer can hold the previous view across driver reactivation.
        store(mapping.view->active,0);
        store(mapping.view->fused,0);
        store(mapping.view->physical,0);
        store(mapping.view->selected,0);
        for (auto& slot:mapping.view->slots) store(slot.stamp,0);
        store(mapping.view->active,1);
        return true;
    }
    void close() {
        if (!mapping.view) return;
        store(mapping.view->active,0);
        mapping.close();
    }
    void fusion(uint32_t id,bool attached,bool physical,bool selected) {
        if (!mapping.view || !id || id>=64) return;
        const auto bit=1ull<<id;
        auto flag=[bit](uint64_t& field,bool enabled) {
            auto word=std::atomic_ref<uint64_t>(field);
            if (enabled) word.fetch_or(bit);
            else word.fetch_and(~bit);
        };
        flag(mapping.view->physical,physical);
        flag(mapping.view->selected,selected);
        flag(mapping.view->fused,attached);
    }
    void publish(uint32_t id,const vr::DriverPose_t& pose,uint32_t size) {
        if (!mapping.view || id>=vr::k_unMaxTrackedDeviceCount || (id==vr::k_unTrackedDeviceIndex_Hmd)!=hmd) return;
        auto& s=state[id];
        auto& slot=mapping.view->slots[id];
        AcquireSRWLockExclusive(&s.lock);
        const uint64_t stamp=2*++s.sequence;
        store(slot.stamp,stamp-1);
        const bool valid=size==sizeof(pose) && pose.poseIsValid && pose.deviceIsConnected &&
                         pose.result==vr::TrackingResult_Running_OK;
        store(slot.tick,GetTickCount64());
        store(slot.valid,valid);
        if (valid) {
            transform(slot.world,pose.vecWorldFromDriverTranslation,pose.qWorldFromDriverRotation);
            transform(slot.body,pose.vecPosition,pose.qRotation);
            transform(slot.head,pose.vecDriverFromHeadTranslation,pose.qDriverFromHeadRotation);
        }
        store(slot.stamp,stamp);
        ReleaseSRWLockExclusive(&s.lock);
    }
};
#endif
} // namespace psvrp::alignment
