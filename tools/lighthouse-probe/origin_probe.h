#pragma once
#include "observer.h"
#include <ostream>
#include <string_view>

namespace psvrp::alignment {
// The diagnostic CLI and production agent have exactly the same capture
// path. Only the CLI receives trace data or accepts an identity baseline.
class OriginSignal {
    HANDLE event;
public:
    OriginSignal(const wchar_t* kind,uint32_t pid) {
        wchar_t name[80]{};
        swprintf_s(name,L"Local\\PSVRP_Pro_%ls_1_%u",kind,pid);
        event=CreateEventW(nullptr,TRUE,FALSE,name);
        if (!event || GetLastError()==ERROR_ALREADY_EXISTS) {
            if (event) CloseHandle(event);
            throw std::runtime_error("原点采集请求已在运行或不可用");
        }
    }
    OriginSignal(const OriginSignal&)=delete;
    OriginSignal& operator=(const OriginSignal&)=delete;
    ~OriginSignal() { reset(); CloseHandle(event); }
    void set() { if (!SetEvent(event)) throw std::runtime_error("无法请求虚拟原点"); }
    void reset() { ResetEvent(event); }
};

class OriginProbe {
    std::ostream* trace;
    IVRSystem& system;
    Reader& reader;
    OriginSignal request,axis;
    uint32_t slot=0;
    Matrix standing;
    ULONGLONG start=0;
    uint32_t find() {
        uint32_t found=0;
        for (uint32_t i=1;i<k_unMaxTrackedDeviceCount;i++) {
            const auto c=system.GetTrackedDeviceClass(i);
            if (c!=TrackedDeviceClass_TrackingReference) continue;
            char s[k_unMaxPropertyStringSize]{};
            ETrackedPropertyError e{};
            system.GetStringTrackedDeviceProperty(i,Prop_SerialNumber_String,s,sizeof(s),&e);
            if (e!=TrackedProp_Success || std::string_view(s)!=originSerial) continue;
            if (found) throw std::runtime_error("检测到多个虚拟原点");
            found=i;
        }
        return found;
    }
    void events() {
        VREvent_t e{};
        while (system.PollNextEvent(&e,sizeof(e))) {
            if (e.eventType==VREvent_Quit) {
                system.AcknowledgeQuit_Exiting();
                throw std::runtime_error("SteamVR 正在退出");
            }
        }
    }
    Matrix read() {
        events();
        if (!reader.connected() || property(system,0,Prop_SerialNumber_String)!="PSVRP-PRO-HMD-1")
            throw std::runtime_error("当前串流未连接对齐代理");
        Poses poses{};
        system.GetDeviceToAbsoluteTrackingPose(TrackingUniverseStanding,0,poses.data(),k_unMaxTrackedDeviceCount);
        const auto head=reader.read(0);
        if (!head || !head->valid || GetTickCount64()-head->tick>48)
            throw TransientSample("未获取到最新头显位姿");
        if (!closePose(standing,matrix(system.GetRawZeroPoseToStandingAbsoluteTrackingPose()),.0005,.03))
            throw std::runtime_error("站姿参考已改变，请重新添加锚点");
        const auto h=compose(fromPose(head->world),compose(fromPose(head->body),fromPose(head->head)));
        if (!closePose(compose(standing,h),tracked(poses[0]),.009,.7))
            throw TransientSample("头显位姿与站姿参考不一致");
        if (!poses[slot].bDeviceIsConnected) throw TransientSample("等待虚拟原点");
        return compose(inverse(standing),tracked(poses[slot]));
    }
    Matrix sample(unsigned minMs,unsigned limitMs,std::optional<bool> expectedIdentity={}) {
        std::optional<Matrix> last;
        auto since=GetTickCount64();
        const auto begin=since;
        while (GetTickCount64()-begin<limitMs) {
            Sleep(20);
            try {
                auto pose=read();
                const auto now=GetTickCount64();
                if (!last || !closePose(*last,pose,.00025,.02)) {
                    last=pose;
                    since=now;
                    if (trace) *trace<<"t="<<now-start<<" ms length="<<1000*metres(pose,identity)
                             <<" mm angle="<<degrees(pose,identity)<<" deg\n";
                }
                // An external calibrator may take several scans to pick up
                // the new reference. Do not advance to the axis while the
                // uncorrected pose is still being published.
                if (expectedIdentity && identityOrigin(pose)!=*expectedIdentity) {
                    since=now;
                    continue;
                }
                if (now-begin>=minMs && now-since>=200) return pose;
            } catch (const TransientSample&) { last.reset(); }
        }
        if (last && expectedIdentity) requireOriginOffset(*last,*expectedIdentity);
        throw std::runtime_error("无法获取稳定的虚拟原点，请确认头显追踪正常后重试");
    }
public:
    OriginProbe(IVRSystem& vr,Reader& r,uint32_t pid,std::ostream* output):trace(output),system(vr),reader(r),request(L"Origin",pid),axis(L"OriginAxis",pid),
        standing(matrix(system.GetRawZeroPoseToStandingAbsoluteTrackingPose())) {}
    Matrix capture(bool baseline) {
        const auto existing=find();
        if (existing && system.IsTrackedDeviceConnected(existing)) throw std::runtime_error("虚拟原点正在使用中");
        if (trace) *trace<<"before: slot="<<existing<<" connected=0\n";
        start=GetTickCount64();
        request.set();
        while (!(slot=find()) && GetTickCount64()-start<2100) { events(); Sleep(20); }
        if (!slot || (existing && existing!=slot)) throw std::runtime_error("虚拟原点未注册或设备编号已变更");
        const auto name=property(system,slot,Prop_TrackingSystemName_String);
        if (trace) *trace<<"during: slot="<<slot<<" class="<<int(system.GetTrackedDeviceClass(slot))
                 <<" tracking="<<name<<"\n";
        if (name!="lighthouse" || reader.published(slot)) throw std::runtime_error("无法确认虚拟原点身份");
        // Allow several asynchronous profile scans before testing an offset.
        auto original=sample(baseline?650:3100,5600,baseline);
        axis.set();
        auto translated=sample(450,2100);
        axis.reset();
        auto back=sample(450,2100);
        const auto relative=compose(inverse(original),translated);
        if (trace) *trace<<"axis: "<<1000*relative[0][3]<<" "<<1000*relative[1][3]<<" "<<1000*relative[2][3]<<" mm\n";
        validateOrigin(original,translated,back,baseline);
        if (find()!=slot) throw std::runtime_error("虚拟原点已改变");
        return original;
    }
    void release() {
        axis.reset();
        request.reset();
        if (!slot) return;
        const auto begin=GetTickCount64();
        Poses poses{};
        do {
            Sleep(25);
            system.GetDeviceToAbsoluteTrackingPose(TrackingUniverseStanding,0,poses.data(),k_unMaxTrackedDeviceCount);
        } while ((system.IsTrackedDeviceConnected(slot) || poses[slot].bDeviceIsConnected ||
                 poses[slot].bPoseIsValid) && GetTickCount64()-begin<1600);
        const bool connected=system.IsTrackedDeviceConnected(slot) || poses[slot].bDeviceIsConnected;
        if (trace) *trace<<"after: slot="<<find()<<" connected="<<connected<<" valid="<<poses[slot].bPoseIsValid
                 <<" wait="<<GetTickCount64()-begin<<" ms\n";
        if (connected || poses[slot].bPoseIsValid) throw std::runtime_error("无法确认虚拟原点已断开");
    }
};

inline Matrix captureOrigin(IVRSystem& system, Reader& reader, uint32_t pid,
                            bool baseline=false, std::ostream* trace=nullptr) {
    OriginProbe origin(system,reader,pid,trace);
    Matrix result;
    try { result=origin.capture(baseline); }
    catch (...) { origin.release(); throw; }
    origin.release();
    return result;
}
} // namespace psvrp::alignment
