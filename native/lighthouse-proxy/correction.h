#pragma once
// Private, leased command for one managed vrserver. Never read commands from
// the diagnostic snapshots; tools which only need to observe stay read-only.
#include "alignment.h"
#include "psvrp_alignment.h"

namespace psvrp::alignment {
constexpr uint64_t leaseMs=1800;
constexpr uint64_t manualLeaseMs=700;
static_assert(vr::k_unMaxTrackedDeviceCount<=64);

// The effective raw pose of the physical room origin when the caller
// computed the submitted correction. Slot zero disables levelling.
struct LevelReference {
    uint32_t id{};
    Matrix pose=identity;
    bool operator==(const LevelReference&) const = default;
};

namespace detail {
// The desktop owns this manual-reset event. It can revoke permission from
// another thread while the pipe client is blocked in a sampling window.
// The server starts before the event exists, so open it only on demand.
class Permit {
    HANDLE event=nullptr;
public:
    Permit()=default;
    Permit(const Permit&)=delete;
    Permit& operator=(const Permit&)=delete;
    ~Permit() { close(); }
    void close() noexcept {
        if (event) CloseHandle(event);
        event=nullptr;
    }
    bool granted(uint32_t server) noexcept {
        if (!event) {
            wchar_t name[80]{};
            swprintf_s(name,L"Local\\PSVRP_Pro_AlignPermit_1_%u",server);
            event=OpenEventW(SYNCHRONIZE,FALSE,name);
        }
        return event && WaitForSingleObject(event,0)==WAIT_OBJECT_0;
    }
};

struct Command {
    uint64_t server,version,agent,tick,devices,stations,matrix[3][4],origin,reference[3][4];
    // The receiver owns a separate seqlock. Its output may change while the
    // same command is acknowledged, without renewing the sender's lease.
    uint64_t accepted,feedback,effective[3][4];
    // A survey needs the physical model even before its first correction.
    // The low six bits name one slot. New requests get a fresh generation
    // so delayed callbacks cannot acknowledge a replacement selection.
    uint64_t pin,pinTick,shown;
    // Independent of the application permit. Only the fused source selector
    // and optical submission consume this measurement, never real devices.
    uint64_t survey,surveyTick,refresh,replayed,outside[3][4];
};
inline bool freshPin(uint64_t tick,uint64_t now) {
    return now>=tick && now-tick<manualLeaseMs;
}
inline bool validTargets(uint64_t devices,uint64_t stations,uint64_t origin) {
    // A reference alone cannot authorize a takeover. Slot zero is the HMD.
    return devices && !((devices|stations)&1) && !(devices&stations) &&
           (!origin || (origin<vr::k_unMaxTrackedDeviceCount && (stations&(uint64_t{1}<<origin))));
}
inline void store(uint64_t& dst,uint64_t value) {
    std::atomic_ref<uint64_t>(dst).store(value,std::memory_order_release);
}
inline void writeMatrix(uint64_t (&dst)[3][4],const Matrix& m) {
    for (int i=0;i<3;++i) for (int j=0;j<4;++j)
        store(dst[i][j],std::bit_cast<uint64_t>(m[i][j]));
}
inline Matrix readMatrix(const uint64_t (&src)[3][4]) {
    Matrix m{};
    for (int i=0;i<3;++i) for (int j=0;j<4;++j)
        m[i][j]=std::bit_cast<double>(load(src[i][j]));
    return m;
}
class ControlMap {
    HANDLE file=nullptr;
protected:
    Command* cmd=nullptr;
    ControlMap()=default;
    ControlMap(const ControlMap&)=delete;
    ControlMap& operator=(const ControlMap&)=delete;
    ~ControlMap() { unmap(); }
    void unmap() {
        if (cmd) UnmapViewOfFile(cmd);
        if (file) CloseHandle(file);
        file=nullptr;
        cmd=nullptr;
    }
    bool map(uint32_t pid,bool create) {
        wchar_t name[80]{};
        swprintf_s(name,L"Local\\PSVRP_Pro_AlignControl_5_%u",pid);
        if (create) {
            file=CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,sizeof(Command),name);
            if (file && GetLastError()==ERROR_ALREADY_EXISTS) unmap(); // never adopt old commands
        } else file=OpenFileMappingW(FILE_MAP_WRITE,FALSE,name);
        if (!file) return false;
        cmd=static_cast<Command*>(MapViewOfFile(file,FILE_MAP_WRITE,0,0,sizeof(Command)));
        if (!cmd) unmap();
        return cmd!=nullptr;
    }
};
} // namespace detail

class Sender : private detail::ControlMap {
    detail::Permit permit;
    HANDLE owner=nullptr;
    uint32_t server=0;
    uint64_t version=0;
    uint64_t generation=GetTickCount64();
public:
    ~Sender() {
        reset();
        if (owner) CloseHandle(owner);
    }
    void connect(uint32_t pid) {
        wchar_t name[80]{};
        swprintf_s(name,L"Local\\PSVRP_Pro_AlignSender_1_%u",pid);
        if (owner || !pid) throw std::runtime_error("无效的空间对齐进程");
        owner=CreateMutexW(nullptr,FALSE,name);
        if (!owner || GetLastError()==ERROR_ALREADY_EXISTS)
            throw std::runtime_error("本次串流已启动空间对齐助手");
        if (!map(pid,false) || detail::load(cmd->server)!=pid)
            throw std::runtime_error("本次 SteamVR 未启用对齐代理");
        server=pid;
        reset();
    }
    void reset() noexcept {
        version=0;
        if (cmd && server) {
            detail::store(cmd->pin,0);
            detail::store(cmd->devices,0);
            detail::store(cmd->stations,0);
        }
        permit.close();
    }
    uint64_t feedbackStamp() const { return detail::load(cmd->feedback); }
    bool replayed(uint64_t stations,bool applied) const {
        using detail::load;
        const auto survey=load(cmd->survey);
        return stations && survey && survey==load(cmd->replayed) && stations==load(cmd->refresh) &&
            (applied ? accepted() && stations==load(cmd->stations) : !load(cmd->accepted));
    }
    void monitor(uint64_t stations,const Matrix& outside) {
        using namespace detail;
        requireRigid(outside);
        const auto next=(load(cmd->survey)&~uint64_t{1})+2;
        store(cmd->survey,next-1);
        store(cmd->refresh,stations&~uint64_t{1});
        writeMatrix(cmd->outside,outside);
        store(cmd->surveyTick,GetTickCount64());
        store(cmd->survey,next);
    }
    // This lease can select a source, never authorize an offset. Only
    // manual polls extend it. An apply leaves the current selection alone.
    void pinPhysical(uint32_t slot) {
        using namespace detail;
        if (!cmd || !server || load(cmd->server)!=server || slot>=vr::k_unMaxTrackedDeviceCount)
            throw std::runtime_error("无效的手动校准设备");
        if (!slot) return store(cmd->pin,0);
        const auto token=load(cmd->pin);
        const auto now=GetTickCount64();
        if ((token&63)==slot && freshPin(load(cmd->pinTick),now)) {
            store(cmd->pinTick,now);
            return;
        }
        store(cmd->pin,0);
        store(cmd->shown,0);
        store(cmd->pinTick,now);
        store(cmd->pin,(++generation<<6)|slot);
    }
    uint64_t confirmedPin() const {
        using namespace detail;
        const auto token=load(cmd->pin);
        return token && token==load(cmd->shown) && freshPin(load(cmd->pinTick),GetTickCount64()) &&
               load(cmd->server)==server && load(cmd->pin)==token ? token : 0;
    }
    void requirePermit() {
        if (!server || !permit.granted(server)) {
            reset();
            throw std::runtime_error("已取消空间对齐，当前按原始位姿输出");
        }
    }
    void submit(uint64_t mask,const Matrix& correction,uint64_t stationMask=0,LevelReference reference={}) {
        using namespace detail;
        requireRigid(correction);
        if (reference.id) requireRigid(reference.pose);
        if (!cmd || !server || load(cmd->server)!=server || !validTargets(mask,stationMask,reference.id))
            throw std::runtime_error("无效的对齐目标");
        requirePermit();
        version=(load(cmd->version)&~uint64_t{1})+2;
        store(cmd->version,version-1);
        store(cmd->agent,GetCurrentProcessId());
        store(cmd->devices,mask);
        store(cmd->stations,stationMask);
        store(cmd->origin,reference.id);
        writeMatrix(cmd->reference,reference.pose);
        writeMatrix(cmd->matrix,correction);
        store(cmd->tick,GetTickCount64());
        store(cmd->version,version);
    }
    bool accepted() const {
        using detail::load;
        return version && load(cmd->server)==server && load(cmd->devices) && load(cmd->version)==version &&
               load(cmd->accepted)==version && GetTickCount64()-load(cmd->tick)<leaseMs;
    }
    std::optional<Matrix> effective() const {
        using detail::load;
        for (int i=0;i<3 && accepted();++i) {
            const auto stamp=load(cmd->feedback);
            if (stamp&1) { YieldProcessor(); continue; }
            const auto result=detail::readMatrix(cmd->effective);
            if (stamp && stamp==load(cmd->feedback) && accepted()) {
                try { requireRigid(result); } catch (...) { return {}; }
                return result;
            }
        }
        return {};
    }
    void renew() {
        requirePermit();
        if (!accepted()) throw std::runtime_error("对齐代理未响应或已超时，已停止接管");
        detail::store(cmd->tick,GetTickCount64());
    }
};

#ifdef _OPENVR_DRIVER_API
// Pick the largest quaternion component to avoid division by a small value
// near a half-turn. Matrices here act on column vectors.
inline vr::HmdQuaternion_t rotation(const Matrix& m) {
    const double trace=m[0][0]+m[1][1]+m[2][2];
    double q[4]{};
    if (trace>0) {
        q[3]=.5*std::sqrt(1+trace);
        for (int i=0;i<3;++i) {
            int j=(i+1)%3,k=(i+2)%3;
            q[i]=(m[k][j]-m[j][k])/(4*q[3]);
        }
    } else {
        int i=m[0][0]>m[1][1]?0:1;
        if (m[2][2]>m[i][i]) i=2;
        int j=(i+1)%3,k=(i+2)%3;
        q[i]=.5*std::sqrt(1+2*m[i][i]-trace);
        q[j]=(m[j][i]+m[i][j])/(4*q[i]);
        q[k]=(m[k][i]+m[i][k])/(4*q[i]);
        q[3]=(m[k][j]-m[j][k])/(4*q[i]);
    }
    const double n=std::sqrt(q[0]*q[0]+q[1]*q[1]+q[2]*q[2]+q[3]*q[3]);
    return {q[3]/n,q[0]/n,q[1]/n,q[2]/n};
}

// OpenHouse reports worldFromDriver * body * driverFromHead. Its room
// adjustment can appear in either of the first two factors. Compare the
// physical reference, never a previously corrected SteamVR pose.
inline std::optional<Matrix> levelChange(const Matrix& reference,const vr::DriverPose_t& p) noexcept {
    if (!p.poseIsValid || !p.deviceIsConnected || p.result!=vr::TrackingResult_Running_OK) return {};
    const auto part=[](const double* t,const vr::HmdQuaternion_t& q) {
        const double values[]{t[0],t[1],t[2],q.w,q.x,q.y,q.z};
        return fromPose(values);
    };
    Matrix live;
    try {
        live=compose(part(p.vecWorldFromDriverTranslation,p.qWorldFromDriverRotation),
            compose(part(p.vecPosition,p.qRotation),part(p.vecDriverFromHeadTranslation,p.qDriverFromHeadRotation)));
    } catch (...) { return {}; }
    if (!closePose(reference,live,.005,8.)) return {};
    const auto delta=compose(reference,inverse(live));
    // Shortest rotation taking delta^T * up back to up. Discard yaw and
    // translation: a real station move must not drag the rest of the room.
    const double x=-delta[1][2],z=delta[1][0],s=1./(1.+delta[1][1]);
    const double tilt=x*x+z*z;
    if (tilt<1e-24) return identity;
    Matrix trim{{{1-z*z*s,-z,x*z*s,0},{z,1-tilt*s,-x,0},{x*z*s,x,1-x*x*s,0}}};
    // In its own room mode OpenHouse LevelPin preserves the projected
    // heading of -Z (X for near-vertical bases). A small yaw coupled to
    // that exact constraint is part of levelling, not a separate turn.
    const int axis=std::hypot(reference[0][2],reference[2][2])<.2 ? 0 : 2;
    const double dot=reference[0][axis]*live[0][axis]+reference[2][axis]*live[2][axis];
    const double cross=reference[0][axis]*live[2][axis]-reference[2][axis]*live[0][axis];
    if (dot>0 && std::abs(cross)<=1e-7*dot && degrees(trim,delta)<.5) trim=delta;
    // Rotate about the saved point, even for a non-zero room origin. Never
    // copy a translation from the live measurement into the correction.
    for (int i=0;i<3;++i) {
        trim[i][3]=reference[i][3];
        for (int j=0;j<3;++j) trim[i][3]-=trim[i][j]*reference[j][3];
    }
    return trim;
}

inline vr::DriverPose_t worldPose(const vr::DriverPose_t& pose,const Matrix& matrix,const vr::HmdQuaternion_t& a) {
    // Compose only the world transform. The driver's local velocities,
    // IMU pose, device-local offsets, and timestamps must remain intact.
    auto out=pose;
    const auto& b=pose.qWorldFromDriverRotation;
    out.qWorldFromDriverRotation={
        a.w*b.w-a.x*b.x-a.y*b.y-a.z*b.z, a.w*b.x+a.x*b.w+a.y*b.z-a.z*b.y,
        a.w*b.y-a.x*b.z+a.y*b.w+a.z*b.x, a.w*b.z+a.x*b.y-a.y*b.x+a.z*b.w};
    for (int i=0;i<3;++i) {
        out.vecWorldFromDriverTranslation[i]=matrix[i][3];
        for (int j=0;j<3;++j)
            out.vecWorldFromDriverTranslation[i]+=matrix[i][j]*pose.vecWorldFromDriverTranslation[j];
    }
    return out;
}

class Receiver final : private detail::ControlMap {
    detail::Permit permit;
    struct State {
        uint64_t devices{},stations{},version{};
        LevelReference reference;
        Matrix command{},trim=identity,m{};
        vr::HmdQuaternion_t q{};
    } current;
    SRWLOCK lock=SRWLOCK_INIT;
    HANDLE agent=nullptr;
    uint64_t seen=0,lastTick=0;
    bool openhouse=false;
    uint64_t survey=0,surveyTick=0;
    Matrix outside=identity;
    uint64_t monitor(uint64_t now) noexcept {
        using namespace detail;
        const auto next=load(cmd->survey);
        if (next && !(next&1) && next!=survey) {
            const auto tick=load(cmd->surveyTick),mask=load(cmd->refresh);
            const auto m=readMatrix(cmd->outside);
            if (next==load(cmd->survey) && tick<=now+32 && now<tick+leaseMs) {
                try { requireRigid(m); } catch (...) { return 0; }
                survey=next;
                surveyTick=tick;
                AcquireSRWLockExclusive(&lock);
                outside=m;
                ReleaseSRWLockExclusive(&lock);
                return mask&~uint64_t{1};
            }
        }
        if (surveyTick && now>=surveyTick+leaseMs) {
            surveyTick=0;
            AcquireSRWLockExclusive(&lock);
            outside=identity;
            ReleaseSRWLockExclusive(&lock);
        }
        return 0;
    }
    std::atomic<uint32_t> watched{};
    std::atomic<uint64_t> pending{};

    // Caller holds lock exclusively. Both a command and a real reference
    // update can change the effective matrix, but only RunFrame accepts
    // commands. Never read handles or issue host calls on the pose thread.
    void feedback() noexcept {
        const auto stamp=detail::load(cmd->feedback);
        detail::store(cmd->feedback,stamp+1);
        detail::writeMatrix(cmd->effective,current.m);
        detail::store(cmd->feedback,stamp+2);
        detail::store(cmd->accepted,current.version);
    }
    void replace(State next) noexcept {
        next.m=compose(next.command,next.trim);
        next.q=rotation(next.m);
        const auto changed=next.m==current.m ? (next.stations^current.stations)
                                            : (next.stations|current.stations);
        current=next;
        watched.store(current.reference.id);
        pending.fetch_or(changed);
        feedback();
    }
    void clear() noexcept {
        permit.close();
        if (!agent) return;
        AcquireSRWLockExclusive(&lock);
        pending.fetch_or(current.stations);
        watched.store(0);
        current={};
        detail::store(cmd->accepted,0);
        ReleaseSRWLockExclusive(&lock);
        CloseHandle(agent);
        agent=nullptr;
    }
public:
    ~Receiver() { close(); }
    // Called only after Writer::open, which checks the managed session
    // and probe flags. Ordinary proxy sessions never create a command map.
    bool open() {
        wchar_t value[2]{};
        if (GetEnvironmentVariableW(L"PSVRP_ALIGNMENT_APPLY",value,2)!=1 || *value!=L'1') return false;
        const auto server=GetCurrentProcessId();
        if (!map(server,true)) return false;
        openhouse=GetEnvironmentVariableW(L"PSVRP_OPENHOUSE_ROOM",value,2)==1 && *value==L'1';
        pending.store(0);
        seen=lastTick=survey=surveyTick=0;
        outside=identity;
        detail::store(cmd->server,server);
        return true;
    }
    void close() {
        if (!cmd) return;
        clear();
        detail::store(cmd->server,0);
        unmap();
    }
    bool enabled() const noexcept { return cmd!=nullptr; }
    // Called by the fused device with its own current slot. Tracking loss
    // cancels the request so the next valid callback needs a new poll.
    uint64_t physicalPin(uint32_t id,bool tracked) noexcept {
        if (!cmd || !id) return 0;
        auto token=detail::load(cmd->pin);
        if ((token&63)!=id) return 0;
        const auto tick=detail::load(cmd->pinTick);
        if (tracked && detail::freshPin(tick,GetTickCount64()))
            return detail::load(cmd->pin)==token ? token : 0;
        std::atomic_ref<uint64_t>(cmd->pin).compare_exchange_strong(token,0);
        return 0;
    }
    void publishedPin(uint64_t token) noexcept {
        if (cmd && token && detail::load(cmd->pin)==token) detail::store(cmd->shown,token);
    }
private:
    template<class Inspect>
    void update(uint64_t now,Inspect inspect) noexcept {
        using namespace detail;
        if (!cmd) return;
        // The writer may exit even halfway through a publication.
        if (agent && (WaitForSingleObject(agent,0)!=WAIT_TIMEOUT || !permit.granted(GetCurrentProcessId())))
            clear();
        const auto version=load(cmd->version);
        if (version&1) {
            // An interrupted publication must not leave a static model
            // corrected forever, even if the sender process is still alive.
            if (agent && now>=lastTick && now-lastTick>=leaseMs) clear();
            return;
        }
        const auto tick=load(cmd->tick);
        if (!load(cmd->devices) || (now>=tick && now-tick>=leaseMs) || tick>now+32) return clear();
        lastTick=tick;
        if (version==seen) return;
        State next{};
        next.version=version;
        next.devices=load(cmd->devices);
        next.stations=load(cmd->stations);
        const auto origin=load(cmd->origin);
        next.reference.pose=readMatrix(cmd->reference);
        const auto pid=load(cmd->agent);
        next.command=readMatrix(cmd->matrix);
        if (load(cmd->version)!=version) return;
        seen=version;
        if (!validTargets(next.devices,next.stations,origin) || !pid || pid>UINT32_MAX) return clear();
        try {
            requireRigid(next.command);
            if (origin) requireRigid(next.reference.pose);
        } catch (...) { return clear(); }
        if (openhouse) next.reference.id=static_cast<uint32_t>(origin);
        if (!agent || GetProcessId(agent)!=pid) {
            clear();
            agent=OpenProcess(SYNCHRONIZE|PROCESS_QUERY_LIMITED_INFORMATION,FALSE,static_cast<DWORD>(pid));
        }
        if (!agent || WaitForSingleObject(agent,0)!=WAIT_TIMEOUT || !permit.granted(GetCurrentProcessId()))
            return clear();
        auto accept=[&](const vr::DriverPose_t* pose) {
            AcquireSRWLockExclusive(&lock);
            if (next.reference.id && next.reference==current.reference) next.trim=current.trim;
            if (pose) next.trim=levelChange(next.reference.pose,*pose).value_or(next.trim);
            replace(next);
            ReleaseSRWLockExclusive(&lock);
        };
        if (next.reference.id) inspect(next.reference.id,accept);
        else accept(nullptr);
    }
public:
    // The bridge serializes both observations and command acceptance under
    // the raw slot lock before acquiring the receiver lock, never in reverse.
    void observe(uint32_t id,const vr::DriverPose_t& pose) noexcept {
        if (!id || watched.load()!=id) return;
        AcquireSRWLockExclusive(&lock);
        if (current.reference.id==id) {
            auto trim=levelChange(current.reference.pose,pose);
            if (trim && *trim!=current.trim) {
                current.trim=*trim;
                current.m=compose(current.command,*trim);
                current.q=rotation(current.m);
                // This callback forwards the reference itself. Refresh
                // other static slots on RunFrame, outside all locks.
                pending.fetch_or(current.stations&~(uint64_t{1}<<id));
                feedback();
            }
        }
        ReleaseSRWLockExclusive(&lock);
    }
    template<class Inspect>
    uint64_t poll(uint64_t now,Inspect inspect) noexcept {
        if (!cmd) return 0;
        update(now,inspect);
        return pending.exchange(0)|monitor(now);
    }
    void replayComplete() noexcept {
        if (cmd && survey && detail::load(cmd->replayed)!=survey)
            detail::store(cmd->replayed,survey);
    }
    Matrix external() noexcept {
        AcquireSRWLockShared(&lock);
        const auto result=outside;
        ReleaseSRWLockShared(&lock);
        return result;
    }
    uint64_t poll(uint64_t now=GetTickCount64()) noexcept {
        return poll(now,[](uint32_t,auto accept) { accept(nullptr); });
    }
    bool corrected(uint32_t id,const vr::DriverPose_t& pose,uint32_t size,vr::DriverPose_t& out) {
        if (!cmd || !id || id>=vr::k_unMaxTrackedDeviceCount || size!=sizeof(pose) ||
            !pose.poseIsValid || !pose.deviceIsConnected ||
            (pose.result!=vr::TrackingResult_Running_OK && pose.result!=vr::TrackingResult_Running_OutOfRange) ||
            !detail::load(cmd->devices)) return false;
        const auto tick=detail::load(cmd->tick);
        if (GetTickCount64()-tick>=leaseMs) return false;
        AcquireSRWLockShared(&lock);
        const auto bit=uint64_t{1}<<id;
        const bool selected=(current.devices&bit) ||
            ((current.stations&bit) && pose.result==vr::TrackingResult_Running_OK);
        const auto matrix=current.m;
        const auto a=current.q;
        ReleaseSRWLockShared(&lock);
        if (!selected) return false;
        out=worldPose(pose,matrix,a);
        return true;
    }
};
#endif
} // namespace psvrp::alignment
