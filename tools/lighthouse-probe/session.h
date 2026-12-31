#pragma once
#include "observer.h"
#include "../../native/lighthouse-proxy/correction.h"
#include <cctype>
#include <functional>
#include <sstream>

namespace psvrp::alignment {

struct Reply {
    bool applied=false;
    uint64_t stationMask=0;
    std::optional<Matrix> total;
    uint64_t universe=0;
    size_t devices=0;
    size_t onlineStations=0;
    std::optional<Matrix> head;
    std::vector<CalibrationTarget> targets;
    std::vector<Station> stations;
    std::vector<StationState> stationStates;
    std::optional<Matrix> delta;
    std::optional<Matrix> effective;
    std::string levelSerial;
    std::string error;
    void describe(const Roster& r,uint32_t confirmedSlot=0) {
        universe=r.universe;
        devices=r.serials.size();
        onlineStations=r.onlineStations;
        head=r.head;
        targets=r.targets;
        for (auto& t:targets) if (t.fused && t.slot!=confirmedSlot) t.display.reset();
        stations=r.stations;
        stationMask=r.stationMask;
        total=r.total;
        stationStates=r.stationStates;
    }
};

// Only compare frames after the proxy has refreshed the same physical
// references. A missing readback cannot prove that a downstream hook left.
struct Monitor {
    Matrix outside=identity;
    std::optional<Matrix> previous;
    uint64_t mask=0,at=0;

    bool observe(const Reply& r,bool replayed,uint64_t now) {
        if (!replayed || !r.error.empty() || !r.total || (r.applied && !r.effective)) {
            previous.reset();
            return false;
        }
        // D = E * A * P. A includes the currently acknowledged level trim.
        auto e=compose(*r.total,inverse(r.effective.value_or(identity)));
        try { requireRigid(e); }
        catch (const std::runtime_error&) { previous.reset(); return false; }
        if (closePose(e,identity,.001,.05)) e=identity;
        // Two nonzero readbacks establish ownership even during continuous
        // adjustment. Follow the latest for fusion, require stability to save.
        const bool sameSource=previous && mask==r.stationMask && now-at<leaseMs &&
            (*previous==identity)==(e==identity);
        const bool confirmed=sameSource && closePose(*previous,e,.002,.08);
        previous=e;
        mask=r.stationMask;
        at=now;
        if (sameSource) outside=e;
        return confirmed;
    }
};

// The UI's snapshot is deliberately insufficient to authorize a write. Check
// the current roster before and after blocking reads and after every change.
template<class Input,class Output>
class Session {
    Input& input;
    Output& output;
    Roster room;
    std::function<Matrix()> readOrigin;
    std::optional<Matrix> active;
    uint64_t appliedStations=0;
    LevelReference level{};
    std::string levelSerial;
    std::optional<Matrix> lastEffective;
    uint64_t previousPin=0;

    void release() {
        output.reset();
        previousPin=0;
        active.reset();
        appliedStations=0;
        level={};
        levelSerial.clear();
        lastEffective.reset();
    }
    void checkRoster() {
        auto latest=input.roster();
        if (room!=latest) {
            throw std::runtime_error("定位设备或房间已改变，请重新确认");
        }
        // Equality checks controllers and trackers, not the base stations.
        // Return the last verified station snapshot to the core for its
        // separate comparison with the map used to request this correction.
        room=std::move(latest);
    }
    void publish() {
        output.apply(room.mask,*active,room.stationMask,level);
        appliedStations=room.stationMask;
        checkRoster();
        output.renew();
    }
    static Matrix readMatrix(std::istream& args) {
        Matrix m{};
        for (auto& row:m) for (auto& x:row)
            if (!std::isspace(args.peek()) || !(args>>x))
                throw std::runtime_error("无效的空间变换");
        requireRigid(m);
        return m;
    }
    void apply(std::istream& args) {
        uint64_t universe{};
        if (args.peek()<'1' || args.peek()>'9' || !(args>>universe))
            throw std::runtime_error("无效的房间编号");
        const auto correction=readMatrix(args);
        LevelReference next{};
        std::string option,serial;
        if (!args.eof() && !std::isspace(args.peek())) throw std::runtime_error("空间变换长度错误");
        if (args>>option) {
            if (option!="level" || !(args>>serial))
                throw std::runtime_error("无效的防漂原点");
            // Use the upstream pose paired with the requested correction,
            // not a later sample taken as the command reaches the agent.
            const auto pose=readMatrix(args);
            if (!(args>>std::ws).eof()) throw std::runtime_error("空间变换长度错误");
            if (auto id=room.stationSlot(serial)) next={id,pose};
            else serial.clear(); // Origin went offline. Apply the requested base correction only.
        }
        if (universe<=1 || universe!=room.universe)
            throw std::runtime_error("当前房间与校准档案不匹配");
        if (!room.mask || room.serials.empty())
            throw std::runtime_error("请打开至少一只 Lighthouse 手柄或 Tracker");
        output.requirePermit();
        if (active && *active==correction && level==next && levelSerial==serial) return;
        level=next;
        levelSerial=std::move(serial);
        lastEffective.reset();
        active=correction;
        publish();
    }
    void refreshStations() {
        // A reference can disappear or change slots during any ACK. Retain
        // the original pair on a mask change only while its identity matches.
        if (room.stationMask!=appliedStations && (!level.id || room.stationSlot(levelSerial)==level.id))
            publish();
        if (level.id && room.stationSlot(levelSerial)!=level.id) {
            if (auto m=output.effective()) lastEffective=m;
            // If the first read raced publication, wait for a coherent value.
            // Never fall back to the unlevelled correction on a missed read.
            if (!lastEffective) return;
            active=lastEffective;
            level={};
            levelSerial.clear();
            lastEffective.reset();
            publish();
        }
    }
public:
    Session(Input& source,Output& target,std::function<Matrix()> probe):
        input(source),output(target),readOrigin(std::move(probe)) {}

    Reply execute(const std::string& line) {
        Reply reply;
        bool hasRoster=false;
        uint32_t confirmedSlot=0;
        try {
            if (line=="reset") {
                // Releasing a correction must succeed even when tracking or
                // the previous universe has already disappeared.
                release();
                try { room=input.roster(); }
                catch (const std::runtime_error&) { room={}; }
                reply.describe(room);
                return reply;
            }
            const bool manual=line.starts_with("manual ");
            const bool applying=line.starts_with("apply ");
            if (!manual && !applying) output.pinPhysical(0);
            const auto before=output.confirmedPin();
            auto current=input.roster();
            const bool changed=active && room!=current;
            room=std::move(current);
            hasRoster=true;
            if (changed) throw std::runtime_error("定位设备或房间已改变，已停止接管");
            if (active) output.renew();
            if (manual) {
                const auto serial=std::string_view(line).substr(7);
                uint32_t slot=0;
                if (room.head && room.universe>1) for (const auto& t:room.targets)
                    if (t.fused && !t.tracker && t.pose && t.serial==serial) slot=t.slot;
                output.pinPhysical(slot);
            } else if (line=="origin" && active) {
                reply.error="添加锚点前请先停用当前对齐";
            } else if (line=="origin") {
                // No controller samples or known universe are required. The
                // temporary reference is disconnected before re-reading the map.
                const auto offset=readOrigin();
                requireOriginOffset(offset,false);
                auto after=input.roster();
                if (room.universe>1 && after.universe>1 && room.universe!=after.universe)
                    throw std::runtime_error("添加锚点期间 Lighthouse 房间已改变，请重试");
                room=std::move(after);
                reply.delta=offset;
            } else if (applying) {
                std::istringstream args(line.substr(6));
                apply(args);
            } else if (line!="status")
                throw std::runtime_error("未知的对齐指令");
            if (active) {
                refreshStations();
                reply.effective=output.effective();
                reply.levelSerial=levelSerial;
                if (level.id && reply.effective) lastEffective=reply.effective;
            }
            // An acknowledgement follows publication to SteamVR. Allow a
            // complete poll for the runtime to replace its old optical pose,
            // then bracket the read with the same uninterrupted lease.
            const auto after=output.confirmedPin();
            if (after && after==before && after==previousPin)
                confirmedSlot=static_cast<uint32_t>(after&63);
            previousPin=after;
        } catch (const std::exception& e) {
            release();
            reply.error=e.what();
        }
        if (hasRoster) reply.describe(room,confirmedSlot);
        reply.applied=active.has_value();
        return reply;
    }
};
} // namespace psvrp::alignment
