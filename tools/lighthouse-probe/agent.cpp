// Local pipe client of the desktop core. Only an explicit apply command can
// start a lease. EOF, expiry and driver shutdown release it independently.
#include "session.h"
#include "manual_marker.h"
#include "origin_probe.h"
#include "openhouse.h"
#include <charconv>
#include <cstdio>
#include <iomanip>
#include <iostream>
#include <string_view>

namespace {
using namespace psvrp::alignment;

struct Target : Sender {
    void apply(uint64_t mask,const Matrix& correction,uint64_t stations,LevelReference reference) {
        submit(mask,correction,stations,reference);
        const auto start=GetTickCount64();
        while (!accepted()) {
            requirePermit();
            if (GetTickCount64()-start>350) throw std::runtime_error("对齐代理未确认变换");
            Sleep(2);
        }
        requirePermit();
    }
};

std::string_view message(std::string_view text) {
    if (!text.empty() && static_cast<unsigned char>(text.front())<128)
        return "无法确认定位和站姿，请检查追踪状态后重试";
    return text;
}

std::string json(const Reply& result,const std::vector<openhouse::Base>& bases,bool marker,
                 const Monitor& monitor,bool verified) {
    std::ostringstream line;
    line<<std::boolalpha<<std::setprecision(17)
        <<"{\"ok\":"<<result.error.empty()<<",\"universe\":"<<result.universe
        <<",\"devices\":"<<result.devices
        <<",\"online_stations\":"<<result.onlineStations
        <<",\"applied\":"<<result.applied<<",\"marker\":"<<marker;
    if (!result.error.empty()) line<<",\"error\":"<<std::quoted(message(result.error));
    const auto writeMatrix=[&](const Matrix& pose) {
        line<<'[';
        const char* sep="";
        for (auto& row:pose) for (double v:row) { line<<sep<<v; sep=","; }
        line<<']';
    };
    line<<",\"external\":"<<(monitor.outside!=identity);
    if (verified) {
        line<<",\"total\":";
        writeMatrix(*result.total);
    }
    if (result.delta) {
        line<<",\"delta\":";
        writeMatrix(*result.delta);
    }
    if (result.effective) {
        line<<",\"effective\":";
        writeMatrix(*result.effective);
    }
    if (!result.levelSerial.empty()) line<<",\"level_serial\":"<<std::quoted(result.levelSerial);
    if (result.head) {
        line<<",\"head\":";
        writeMatrix(*result.head);
    }
    line<<",\"targets\":[";
    const char* sep="";
    for (const auto& target:result.targets) {
        line<<sep<<"{\"serial\":"<<std::quoted(target.serial)<<",\"tracker\":"<<target.tracker
            <<",\"role\":"<<std::quoted(target.role);
        if (target.pose) {
            line<<",\"pose\":";
            writeMatrix(*target.pose);
        }
        if (target.display) {
            line<<",\"display\":";
            writeMatrix(*target.display);
        }
        line<<'}';
        sep=",";
    }
    line<<"],\"stations\":[";
    sep="";
    for (const auto& station:result.stations) {
        line<<sep<<"{\"serial\":"<<std::quoted(station.serial)<<",\"pose\":";
        writeMatrix(station.pose);
        line<<'}';
        sep=",";
    }
    line<<"],\"station_states\":[";
    sep="";
    for (const auto& state:result.stationStates) {
        line<<sep<<"{\"serial\":"<<std::quoted(state.serial)
            <<",\"connected\":"<<state.connected<<",\"valid\":"<<state.valid;
        if (state.standing) {
            line<<",\"standing\":";
            writeMatrix(*state.standing);
        }
        line<<'}';
        sep=",";
    }
    line<<"],\"openhouse_bases\":[";
    sep="";
    for (const auto& base:bases) {
        line<<sep<<"{\"serial\":"<<std::quoted(base.serial)
            <<",\"visible\":"<<base.visible<<",\"origin\":"<<base.origin<<",\"uncertainty_mm\":";
        if (base.uncertaintyMm) line<<*base.uncertaintyMm;
        else line<<"null";
        line<<'}';
        sep=",";
    }
    line<<']';
    return line.str()+'}';
}
} // namespace

int main(int argc,char** argv) try {
    if (argc!=3 || std::string_view(argv[1])!="--pid") return 1;
    uint32_t pid{};
    const auto end=argv[2]+std::string_view(argv[2]).size();
    const auto parsed=std::from_chars(argv[2],end,pid);
    if (parsed.ec!=std::errc{} || parsed.ptr!=end || !pid) return 1;
    // Check for the managed server's dedicated maps before calling OpenVR.
    // Never launch SteamVR or connect to arbitrary standalone HMD sessions.
    Reader ready;
    if (!ready.open(pid)) return 2;
    vr::EVRInitError error{};
    auto* system=vr::VR_Init(&error,vr::VRApplication_Background);
    if (!system || error!=vr::VRInitError_None) return 2;
    struct Shutdown { ~Shutdown() { vr::VR_Shutdown(); } } shutdown;
    Observer observer(*system,pid);
    Target sender;
    sender.connect(pid);
    Session session(observer,sender,[&] { return captureOrigin(*system,ready,pid); });
    ManualMarker marker{vr::VROverlay()};
    Monitor monitor;
    std::string line;
    while (std::getline(std::cin,line)) {
        marker.route(line);
        const auto stamp=sender.feedbackStamp();
        const auto result=session.execute(line);
        // A reset can clear the proxy lease while SteamVR still holds the
        // old pose. Never interpret a command's own readback as an offset.
        const bool verified=monitor.observe(result,
            (line=="status" || line.starts_with("manual ")) &&
            stamp==sender.feedbackStamp() && !(stamp&1) &&
            sender.replayed(result.stationMask,result.applied),GetTickCount64());
        // Monitoring and fusion stay live even with alignment switched off.
        sender.monitor(result.stationMask,monitor.outside);
        const bool visible=marker.update(result);
        if (!result.error.empty()) std::cerr<<"Alignment: "<<result.error<<'\n';
        if (!(std::cout<<json(result,openhouse::readRoom(pid,result.universe),visible,monitor,verified)<<std::endl)) break;
    }
    return 0;
} catch (const std::exception& error) {
    std::cerr<<"Alignment startup: "<<error.what()<<"\n";
    return 2;
}
