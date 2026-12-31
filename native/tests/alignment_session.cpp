#include "../../tools/lighthouse-probe/session.h"
#include "../../tools/lighthouse-probe/manual_marker.h"
#include "../../tools/lighthouse-probe/openhouse.h"
#include <cstdio>
#include <limits>

namespace {
using namespace psvrp::alignment;
constexpr Matrix turn{{{0,0,1,.25},{0,1,0,.5},{-1,0,0,.75}}};
constexpr auto apply="apply 42 0 0 1 0.25 0 1 0 0.5 -1 0 0 0.75";
// The application lease depends only on the roster, never on a valid sample.
struct Rig {
    Roster devices{42,(1ull<<3)|(1ull<<7),{"tracker","index"},{}};
    Matrix external=identity;
    Matrix actor=identity;
    LevelReference level{};
    uint64_t lastStations{};
    int writes{},renewals{};
    uint64_t pin{},shown{},generation{};
    bool acknowledged=true,permitted=true,readable=true;
    std::function<void()> onApply;
    Roster roster() {
        if (devices.universe==1) throw std::runtime_error("unresolved room");
        return devices;
    }
    void requirePermit() {
        if (!permitted) throw std::runtime_error("cancelled");
    }
    void renew() {
        requirePermit();
        if (!acknowledged) throw std::runtime_error("lease expired");
        ++renewals;
    }
    std::optional<Matrix> effective() const {
        if (!readable) return {};
        return actor;
    }
    void pinPhysical(uint32_t slot) {
        if (!slot) pin=0;
        else if ((pin&63)!=slot) pin=(++generation<<6)|slot;
    }
    uint64_t confirmedPin() const { return pin==shown ? pin : 0; }
    void reset() { actor=identity; lastStations=pin=0; level={}; }
    void apply(uint64_t mask,Matrix m,uint64_t stations,LevelReference reference) {
        if (mask!=devices.mask || stations!=devices.stationMask) throw std::runtime_error("mask");
        if (reference.id && !(stations&(1ull<<reference.id))) throw std::runtime_error("invalid origin");
        lastStations=stations;
        level=reference;
        ++writes;
        actor=m;
        if (!acknowledged) throw std::runtime_error("no ACK");
        if (onApply) onApply();
    }
};

void check(bool ok,const char* msg) { if (!ok) throw std::runtime_error(msg); }

void testSession() {
    Rig rig;
    Session session(rig,rig,[&]{ return rig.external; });
    auto fail=[&](const std::string& command) {
        auto r=session.execute(command);
        check(!r.error.empty() && !r.applied && rig.actor==identity,"rejected command retained correction");
    };
    fail("apply 42 1");
    fail("apply 43 0 0 1 0.25 0 1 0 0.5 -1 0 0 0.75");
    fail("apply 42 1 0 0 0 0 1 0 0 0 0 -1 0");
    fail(std::string(apply)+" trailing");
    fail("origin");
    rig.external=turn;
    auto r=session.execute("origin");
    check(r.error.empty() && r.delta==turn && !r.applied && r.devices==2 && r.universe==42,"origin");
    r=session.execute(apply);
    check(r.applied && r.effective==turn && r.levelSerial.empty() && rig.actor==turn && rig.writes==1,"apply");
    r=session.execute("origin");
    check(!r.error.empty() && !r.delta && r.applied && rig.actor==turn,"active probe must not overwrite correction");
    const int renewed=rig.renewals;
    check(session.execute(apply).applied && session.execute("status").applied &&
          rig.writes==1 && rig.renewals==renewed+2,"unchanged correction should only renew");
    check(session.execute("apply 42 1 0 0 0.1 0 1 0 0 0 0 1 0").applied &&
          rig.actor[0][3]==.1 && rig.writes==2,"hot update");
    rig.devices.universe=43;
    fail("status");
    rig.devices.universe=42;
    check(session.execute(apply).applied,"restore");
    auto both=rig.devices;
    rig.devices.mask=1ull<<3;
    rig.devices.serials.pop_back();
    fail("status");
    r=session.execute("status");
    check(r.error.empty() && r.devices==1 && r.universe==42 && !r.applied,"one device after switch");
    check(session.execute(apply).applied,"restore with one device");
    rig.devices=both;
    fail("status");
    check(session.execute("reset").devices==2 && session.execute(apply).applied,"restore after reconnect");
    rig.devices.serials[1]="replacement";
    fail("status");
    check(session.execute(apply).applied,"restore after device replacement");
    rig.devices.universe=1;
    check(session.execute("reset").error.empty(),"reset while room unavailable");
    rig.devices={};
    r=session.execute("reset");
    check(!r.applied && !r.devices && !r.universe,"reset");
    fail(apply);
}

void testManualTargets() {
    Rig rig;
    Session session(rig,rig,[&]{ return rig.external; });
    TrackedDevicePose_t runtime{};
    runtime.bPoseIsValid=runtime.bDeviceIsConnected=true;
    runtime.eTrackingResult=TrackingResult_Running_OK;
    for (int i=0;i<3;++i) for (int j=0;j<4;++j)
        runtime.mDeviceToAbsoluteTracking.m[i][j]=static_cast<float>(turn[i][j]);
    Sample sample{};
    sample.sequence=1;
    sample.valid=true;
    sample.tick=100;
    sample.world[3]=sample.body[3]=sample.head[3]=1;
    sample.world[0]=1;
    sample.body[1]=2;
    sample.head[2]=3;
    auto raw=identity;
    raw[0][3]=1; raw[1][3]=2; raw[2][3]=3;
    check(livePose(sample,runtime,148)==raw,"target pose used runtime correction or omitted transform");
    check(!livePose(sample,runtime,149) && !livePose(sample,runtime,99),"stale or future sample");
    auto invalid=sample;
    invalid.valid=false;
    check(!livePose(invalid,runtime,100),"invalid sample");
    invalid=sample;
    invalid.body[3]=0;
    check(!livePose(invalid,runtime,100),"invalid upstream quaternion");
    auto lost=runtime;
    lost.bPoseIsValid=false;
    check(!livePose(sample,lost,100),"invalid runtime tracking");

    const auto original=rig.devices;
    auto roster=[&](bool headset,bool selected) {
        Roster room{};
        room.universe=42;
        if (headset) room.head=livePose(sample,runtime,110);
        room.addDevice(3,"tracker",TrackedDeviceClass_GenericTracker,TrackedControllerRole_Invalid,true,sample,runtime,110);
        room.addDevice(7,"index",TrackedDeviceClass_Controller,TrackedControllerRole_RightHand,selected,sample,runtime,110,true);
        check(original==room,"sampling changed lease identity");
        return room;
    };
    rig.devices=roster(true,true);
    auto r=session.execute(apply);
    check(r.applied && r.head==raw && r.targets.size()==2 &&
          r.targets[0].tracker && r.targets[0].role.empty() && r.targets[0].pose==raw &&
          !r.targets[1].tracker && r.targets[1].role=="right" && r.targets[1].pose==raw,
          "missing or corrected calibration target");
    rig.devices=roster(true,false);
    r=session.execute("status");
    check(r.applied && r.targets.size()==2 && r.targets[0].pose && r.targets[1].pose==raw &&
          !r.targets[1].display && !rig.pin,"optical source hid a fresh raw pose or leaked a displayed hand");
    rig.devices=roster(false,true);
    r=session.execute("status");
    check(r.applied && !r.head && r.targets.size()==2 && !r.targets[0].pose && !r.targets[1].pose,
          "head tracking loss allowed manual sampling or invalidated lease");
    auto room=roster(true,true);
    room.addDevice(8,"index",TrackedDeviceClass_Controller,TrackedControllerRole_LeftHand,true,sample,runtime,110);
    room.addDevice(9,"bad\nserial",TrackedDeviceClass_Controller,TrackedControllerRole_LeftHand,true,sample,runtime,110);
    check(room.serials.size()==4 && room.targets.size()==1 && room.targets[0].serial=="tracker",
          "ambiguous or unsafe manual target");

    const auto trackedPose=[](const Matrix& m) {
        TrackedDevicePose_t p{};
        p.bPoseIsValid=p.bDeviceIsConnected=true;
        p.eTrackingResult=TrackingResult_Running_OK;
        for (int i=0;i<3;++i) for (int j=0;j<4;++j)
            p.mDeviceToAbsoluteTracking.m[i][j]=static_cast<float>(m[i][j]);
        return p;
    };
    Poses poses{};
    const auto standing=trackedPose(turn).mDeviceToAbsoluteTracking;
    {
        Roster references;
        references.head=raw;
        references.addStation(4,"a",sample);
        references.addStation(5,"b",sample);
        poses[0]=trackedPose(compose(turn,raw));
        auto local=identity;
        local[0][3]=1;
        const auto total=compose(turn,local);
        poses[4]=poses[5]=trackedPose(compose(turn,compose(total,raw)));
        references.readDisplays(poses,standing,standing,1);
        Reply sampleReply;
        sampleReply.describe(references);
        sampleReply.applied=true;
        sampleReply.effective=local;
        Monitor monitor;
        check(references.total && closePose(*references.total,total) && !monitor.observe(sampleReply,false,1) &&
              !monitor.observe(sampleReply,true,101) && monitor.observe(sampleReply,true,201) &&
              closePose(monitor.outside,turn),"external transform order or replay gating");
        poses[4]=trackedPose(compose(turn,compose(local,raw)));
        references.readDisplays(poses,standing,standing,1);
        sampleReply.describe(references);
        check(!references.total && !monitor.observe(sampleReply,true,301) && closePose(monitor.outside,turn),
              "mixed stations cleared external transform");
        poses[5]=poses[4];
        references.readDisplays(poses,standing,standing,1);
        sampleReply.describe(references);
        check(!monitor.observe(sampleReply,true,401) && monitor.observe(sampleReply,true,501) &&
              monitor.outside==identity,"mistook internal correction for external");
        sampleReply.applied=false;
        sampleReply.effective.reset();
        sampleReply.total=turn;
        check(!monitor.observe(sampleReply,true,601),"one frame took ownership");
        sampleReply.total=total;
        check(!monitor.observe(sampleReply,true,701) && monitor.outside==total,
              "moving offset must affect fusion but not authorize a save");
    }
    const auto display=compose(turn,raw);
    poses[0]=trackedPose(compose(turn,raw));
    poses[3]=poses[7]=trackedPose(compose(turn,display));
    rig.devices=roster(true,false);
    rig.devices.readDisplays(poses,standing,standing,32);
    check(!rig.devices.targets[1].display,"optical palm entered display readback");
    r=session.execute("status");
    check(r.applied && r.targets[0].pose==raw && r.targets[0].display==display && !r.targets[1].display,
          "display mixed Standing, upstream pose or optical hand");
    auto changed=standing;
    changed.m[0][3]+=.001f;
    rig.devices.readDisplays(poses,standing,changed,1);
    check(!rig.devices.targets[0].display,"changed Standing retained a stale display pose");
    rig.devices.readDisplays(poses,standing,standing,33);
    check(!rig.devices.targets[0].display,"slow comparison accepted");
    poses[0].mDeviceToAbsoluteTracking.m[0][3]+=.02f;
    rig.devices.readDisplays(poses,standing,standing,1);
    r=session.execute("status");
    check(r.applied && r.targets[0].pose==raw && !r.targets[0].display,
          "HMD mismatch exposed display or revoked raw pose or lease");
    poses[0]=trackedPose(compose(turn,raw));
    rig.devices=roster(true,true);
    poses[7].bPoseIsValid=false;
    rig.devices.readDisplays(poses,standing,standing,1);
    check(rig.devices.targets[0].display==display && !rig.devices.targets[1].display,
          "lost target invalidated another device or retained its display");
    Roster stale{};
    stale.head=raw;
    stale.addDevice(7,"index",TrackedDeviceClass_Controller,TrackedControllerRole_RightHand,false,sample,runtime,199,true);
    check(!stale.targets[0].pose,"stale raw sample offered for calibration");
}

struct Overlays {
    bool open=false,shown=false,fail=false;
    uint32_t slot=0,uploads=0;
    Matrix local{};
    int CreateOverlay(const char*,const char*,VROverlayHandle_t* handle) {
        check(!open,"marker leaked");
        open=true;
        *handle=1;
        return 0;
    }
    int SetOverlayFlag(uint64_t,VROverlayFlags,bool) { return 0; }
    int SetOverlayInputMethod(uint64_t,VROverlayInputMethod method) { return method!=VROverlayInputMethod_None; }
    int SetOverlayWidthInMeters(uint64_t,float) { return 0; }
    int SetOverlayRaw(uint64_t,void*,uint32_t,uint32_t,uint32_t) { ++uploads; return fail; }
    int SetOverlayTransformTrackedDeviceRelative(uint64_t,uint32_t id,const HmdMatrix34_t* pose) {
        slot=id;
        local=matrix(*pose);
        return 0;
    }
    int ShowOverlay(uint64_t) { shown=true; return 0; }
    bool IsOverlayVisible(uint64_t) { return shown; }
    void HideOverlay(uint64_t) { shown=false; }
    void DestroyOverlay(uint64_t) { check(!shown,"destroyed visible marker"); open=false; }
};

void testManualMarker() {
    Rig rig;
    rig.devices.head=identity;
    rig.devices.targets={{"tracker",true,"",identity,3},{"index",false,"right",identity,7}};
    Session session(rig,rig,[&]{ return rig.external; });
    Overlays overlays;
    {
        ManualMarker marker(&overlays);
        auto send=[&](std::string command) {
            marker.route(command);
            const auto r=session.execute(command);
            check(r.error.empty(),"overlay command reached session");
            return marker.update(r);
        };
        check(!send("manual tracker") && !rig.writes && !overlays.open,"marker started a lease");
        check(send(apply) && overlays.slot==3 && send("manual tracker") && overlays.uploads==1,
              "marker missing after apply or repeated texture upload");
        auto visible=compose(turn,overlays.local);
        check(metres(visible,turn)==0,"device origin not preserved");
        for (int i=0;i<3;++i)
            check(std::abs(visible[i][2]+turn[i][3]/metres(turn,identity))<1e-6,"marker facing away");
        auto display=identity;
        display[2][3]=-1;
        rig.devices.targets[0].display=display;
        check(send("manual tracker") && overlays.local==identity,
              "marker ignored external rotation in display readback");
        rig.devices.targets[0].display.reset();
        check(send("manual tracker") && overlays.local==identity,"transient readback loss flipped marker");
        rig.devices.head=turn;
        rig.devices.head->at(1)[3]-=1;
        check(send("manual index") && overlays.slot==7 && overlays.uploads==2 &&
              compose(turn,overlays.local)[1][2]==-1.,"vertical marker or target switch");
        rig.devices.targets[1].pose.reset();
        check(!send("manual index") && !overlays.open && rig.actor==turn,"lost pose retained marker");
        overlays.fail=true;
        check(!send("manual tracker") && !overlays.open && rig.actor==turn,"overlay failure broke lease");
        overlays.fail=false;
        check(send("manual tracker") && !send("status") && !overlays.open &&
              !send(apply) && !overlays.open,"automatic status retained manual selection");
        check(send("manual tracker") && !send("reset") && !overlays.open,"reset retained marker");
        check(!send(apply) && send("manual tracker"),"final marker");
    }
    check(!overlays.open,"EOF retained marker");
}

void testPhysicalSurvey() {
    Rig rig;
    rig.devices.head=identity;
    rig.devices.targets={{"tracker",true,"",identity,3,turn},{"index",false,"right",identity,7,turn,true}};
    Session session(rig,rig,[&]{ return rig.external; });
    Overlays overlays;
    ManualMarker marker(&overlays);
    auto send=[&](std::string line) {
        marker.route(line);
        auto r=session.execute(line);
        marker.update(r);
        return r;
    };
    check(!send("status").targets[1].display && !rig.pin,"automatic status began a survey");
    auto r=send("manual index");
    check(!r.targets[1].display && r.targets[1].pose && (rig.pin&63)==7 && !rig.writes,
          "first poll must select only the physical source before coarse measurement");
    const auto token=rig.pin;
    check(send(apply).applied && !overlays.open && rig.pin==token,"apply cleared selection or showed a palm");
    rig.shown=token;
    check(!send("manual index").targets[1].display && !overlays.open,"switching frame exposed the old display");
    check(send("manual index").targets[1].display==turn && overlays.open && overlays.slot==7,
          "confirmed physical pose did not unlock the survey");
    check(send(apply).targets[1].display==turn && rig.pin==token && overlays.open,"hot correction dropped source");
    rig.devices.targets[1].pose.reset();
    check(!send("manual index").targets[1].display && !rig.pin && !overlays.open,"occlusion retained a pin");
    rig.devices.targets[1].pose=identity;
    check(!send("manual index").targets[1].display && rig.pin!=token && !overlays.open,"stale pin ACK reused");
    check(send("manual tracker").targets[0].display==turn && !rig.pin,"tracker pinned a controller");
    send("manual index");
    check(!send("status").targets[1].display && !rig.pin && !overlays.open,"status retained manual control");
    send("manual index");
    check(!send("reset").applied && !rig.pin,"reset retained manual control");
    send("manual index");
    check(!send("apply 42 bad").error.empty() && !rig.pin,"failure retained manual control");
    send("manual index");
    rig.devices.universe=1;
    check(!send("manual index").error.empty() && !rig.pin,"lost roster retained manual control");
}

void testApplyStationChanges() {
    Rig rig;
    Session session(rig,rig,[&]{ return rig.external; });
    const auto empty=rig.devices;
    Sample sample{};
    sample.world[3]=sample.body[3]=sample.head[3]=1;
    sample.sequence=1;
    sample.valid=true;
    rig.devices.addStation(5,"LHB-a",sample);
    rig.onApply=[&] {
        rig.devices=empty;
        rig.devices.noteStation("LHB-a",false);
    };
    auto r=session.execute(apply);
    check(r.applied && r.error.empty() && r.universe==42 && r.devices==2 &&
          !r.onlineStations && r.stations.empty() && r.stationStates.size()==1 &&
          !r.stationStates[0].connected && !r.stationStates[0].valid && !rig.lastStations,
          "apply retained a disconnected station");

    rig.onApply={};
    rig.devices.addStation(5,"LHB-a",sample);
    rig.devices.addStation(8,"LHB-b",sample);
    r=session.execute("status");
    check(r.applied && r.devices==2 && rig.lastStations==((1ull<<5)|(1ull<<8)) &&
          r.stations[0].pose==identity && rig.actor==turn,"late bases not updated or raw map changed");
    const int writes=rig.writes;
    check(session.execute("status").applied && rig.writes==writes,"unnecessary station reset");
    rig.devices=empty;
    rig.devices.addStation(5,"LHB-a",sample);
    check(session.execute("status").applied && rig.lastStations==(1ull<<5),"stale station after disconnect");
    rig.onApply=[&] {
        rig.devices=empty;
        sample.valid=false;
        rig.devices.addStation(5,"LHB-a",sample);
    };
    r=session.execute("apply 42 1 0 0 0.1 0 1 0 0 0 0 1 0");
    check(r.applied && r.error.empty() && r.onlineStations==1 && r.stations.empty() && !rig.lastStations &&
          r.stationStates.size()==1 && r.stationStates[0].connected && !r.stationStates[0].valid,
          "hot apply retained an invalid station pose");

    rig.onApply=[&] { rig.devices.serials[0]="replacement"; };
    r=session.execute(apply);
    check(!r.applied && !r.error.empty() && rig.actor==identity,
          "device replacement during hot apply did not revoke correction");
}

void testLevelReference() {
    Rig rig;
    Session session(rig,rig,[&]{ return rig.external; });
    const auto bare=rig.devices;
    Sample sample{};
    sample.world[3]=sample.body[3]=sample.head[3]=1;
    sample.sequence=1;
    sample.valid=true;
    rig.devices.addStation(5,"LHB-a",sample);
    rig.devices.noteStation("offline",false);
    rig.devices.addStation(9,"searching",{});
    const std::string raw=" 1 0 0 2 0 1 0 1 0 0 1 -3";
    const std::string command=std::string(apply)+" level LHB-a"+raw;
    auto reject=[&](const std::string& line) {
        auto r=session.execute(line);
        check(!r.applied && !r.error.empty() && !r.effective && r.levelSerial.empty() &&
              !rig.writes,"invalid level accepted");
    };
    reject(std::string(apply)+" level LHB-a 1 0 0");
    reject(std::string(apply)+" level LHB-a 1 0 0 0 0 1 0 0 0 0 -1 0");
    reject(std::string(apply)+"level LHB-a"+raw);
    reject(command+" trailing");
    for (const auto* serial:{"offline","searching","missing","index"}) {
        auto plain=session.execute(std::string(apply)+" level "+serial+raw);
        check(plain.applied && plain.effective==turn && plain.levelSerial.empty() && !rig.level.id,
              "unavailable reference did not fall back to requested correction");
    }
    const auto plainWrites=rig.writes;
    auto r=session.execute(command);
    Matrix snapshot=identity;
    snapshot[0][3]=2; snapshot[1][3]=1; snapshot[2][3]=-3;
    const LevelReference expected{5,snapshot};
    check(r.applied && r.levelSerial=="LHB-a" && rig.level==expected &&
          rig.writes==plainWrites+1 && r.effective==turn,"did not retain paired level reference");
    rig.devices.stations[0].pose=turn;
    rig.devices.addStation(6,"LHB-b",sample);
    r=session.execute("status");
    check(r.applied && rig.writes==plainWrites+2 && rig.level==expected && rig.lastStations==((1ull<<5)|(1ull<<6)),
          "station update changed level reference");
    auto adjusted=turn;
    adjusted[1][3]=.725;
    rig.actor=adjusted;
    r=session.execute(command);
    check(r.applied && r.effective==adjusted && rig.writes==plainWrites+2,"repeated apply reset live adjustment");
    rig.readable=false;
    r=session.execute("status");
    check(r.applied && !r.effective && r.levelSerial=="LHB-a","missed feedback revoked alignment");
    rig.devices=bare;
    rig.devices.addStation(6,"LHB-b",sample);
    r=session.execute("status");
    check(r.applied && r.levelSerial.empty() && !rig.level.id && rig.actor==adjusted &&
          rig.lastStations==(1ull<<6),"lost reference did not freeze last known effective correction");
    rig.readable=true;
    rig.devices.addStation(5,"LHB-a",sample);
    r=session.execute("status");
    check(r.applied && r.levelSerial.empty() && !rig.level.id && r.effective==adjusted,
          "reference resumed without an explicit apply");
    check(session.execute(command).applied && rig.level==expected,"explicit level restore");
    rig.actor=adjusted;
    rig.devices=bare;
    rig.devices.addStation(5,"LHB-b",sample);
    rig.devices.addStation(6,"LHB-a",sample);
    r=session.execute("status");
    check(r.applied && r.effective==adjusted && !rig.level.id && r.levelSerial.empty(),
          "slot reuse retained level or reset latest correction");
    check(session.execute(command).applied && rig.level.id==6,"new slot not resolved");
    check(session.execute(apply).applied && !rig.level.id,"explicit removal retained level");
    rig.onApply=[&] {
        if (!rig.level.id) return;
        rig.actor=adjusted;
        rig.devices=bare;
        rig.devices.addStation(6,"LHB-a",{});
    };
    r=session.execute(command);
    check(r.applied && r.effective==adjusted && !rig.level.id && r.levelSerial.empty() &&
          !rig.lastStations,"reference invalidated during ACK");
    r=session.execute("reset");
    check(!r.applied && !r.effective && r.levelSerial.empty(),"reset retained active state");
}

void testCancellation() {
    Rig rig;
    Session session(rig,rig,[&]{ return rig.external; });
    rig.permitted=false;
    check(!session.execute(apply).applied && !rig.writes,"missing permit authorized a write");
    rig.permitted=true;
    rig.onApply=[&] { rig.permitted=false; };
    auto r=session.execute(apply);
    check(!r.applied && r.error=="cancelled" && rig.actor==identity && rig.writes==1,
          "cancellation during apply");
    check(!session.execute(apply).applied && rig.writes==1,"cancelled request reapplied");
    rig.onApply={};
    rig.permitted=true;
    rig.acknowledged=false;
    r=session.execute(apply);
    check(!r.applied && r.error=="no ACK" && rig.actor==identity,"unacknowledged correction retained");
    rig.acknowledged=true;
    check(session.execute(apply).applied,"new permission");
    rig.permitted=false;
    check(!session.execute("status").applied && rig.actor==identity,"cancellation on renewal");
    rig.permitted=true;
    check(session.execute(apply).applied,"resume");
    rig.acknowledged=false;
    check(!session.execute("status").applied && rig.actor==identity,"expired lease retained");
}

void testOrigin() {
    Rig rig;
    rig.devices={};
    bool switchRoom=false;
    Session session(rig,rig,[&]{
        if (switchRoom) rig.devices.universe=43;
        return turn;
    });
    auto r=session.execute("origin");
    check(!r.applied && r.delta==turn && !r.devices && !r.universe && r.error.empty(),"empty room");
    check(!rig.writes,"probe issued a correction");
    rig.devices.noteUniverse(42);
    Sample sample{};
    sample.world[3]=sample.body[3]=sample.head[3]=1;
    sample.world[0]=1; sample.body[1]=2; sample.head[2]=3;
    sample.sequence=4;
    sample.tick=1; // Static bases can keep their last published value indefinitely.
    rig.devices.addStation(1,"inactive",sample);
    auto searching=session.execute("status");
    check(searching.onlineStations==1 && searching.stations.empty(),"searching station is online without a valid pose");
    check(searching.stationStates.size()==1 && searching.stationStates[0].connected &&
          !searching.stationStates[0].valid,"missing searching state");
    rig.devices.noteStation("LHB-abc",false);
    rig.devices.noteStation("LHB-abc",false);
    rig.devices.noteStation("LHB-offline",false);
    rig.devices.noteStation(originSerial,false);
    rig.devices.noteStation("invalid\nserial",true);
    searching=session.execute("status");
    check(searching.stationStates.size()==3 && !searching.stationStates[1].connected &&
          !searching.stationStates[2].valid && searching.onlineStations==1,"disconnected reference counted or duplicated");
    sample.valid=true;
    rig.devices.addStation(2,originSerial,sample);
    rig.devices.addStation(0,"HMD",sample);
    rig.devices.addStation(k_unMaxTrackedDeviceCount,"invalid",sample);
    auto broken=sample;
    broken.body[3]=0;
    rig.devices.addStation(4,"bad",broken);
    check(rig.devices.stations.empty() && !rig.devices.stationMask,"invalid reference in map");
    check(rig.devices.onlineStations==2,"exclude the virtual reference from online count");
    TrackedDevicePose_t runtime{};
    runtime.bPoseIsValid=runtime.bDeviceIsConnected=true;
    runtime.eTrackingResult=TrackingResult_Running_OK;
    for (int i=0;i<3;i++) for (int j=0;j<4;j++)
        runtime.mDeviceToAbsoluteTracking.m[i][j]=static_cast<float>(turn[i][j]);
    rig.devices.addStation(5,"LHB-abc",sample,runtime);
    auto room=rig.devices;
    runtime.mDeviceToAbsoluteTracking.m[1][1]=0;
    rig.devices.addStation(8,"LHB-def",sample,runtime);
    check(rig.devices.stationMask==((1ull<<5)|(1ull<<8)),"wrong station targets");
    check(room==rig.devices,"base updates changed controller mask");
    r=session.execute("origin");
    check(r.delta==turn && !r.devices && r.stations.size()==2 && r.universe==42,"bases without trackers");
    const auto& s=r.stations.front();
    check(s.serial=="LHB-abc" && s.pose[0][3]==1 && s.pose[1][3]==2 && s.pose[2][3]==3,"raw base pose");
    check(r.stationStates[1].standing==turn && !r.stationStates.back().standing,
          "runtime readback was lost or invalid rotation accepted");
    check(r.stationStates.size()==5 && r.stationStates[1].connected && r.stationStates[1].valid &&
          r.stationStates[1].serial==s.serial && !r.stationStates[3].valid,"validity differs from station map");
    rig.devices.noteStation("LHB-abc",false);
    check(rig.devices.stationStates[1].valid && rig.devices.stationStates[1].connected,
          "older registration hid valid observation");
    check(session.execute("status").stations.size()==2,"status missing map");
    check(!session.execute(apply).applied && !rig.writes,"bases authorized a write");
    switchRoom=true;
    r=session.execute("origin");
    check(!r.error.empty() && !r.delta,"room changed while probing");
    bool conflict=false;
    try { room.noteUniverse(44); } catch (const std::runtime_error&) { conflict=true; }
    check(conflict,"inconsistent rooms accepted");
    conflict=false;
    try { room.addStation(6,"LHB-abc",sample); } catch (const std::runtime_error&) { conflict=true; }
    check(conflict,"duplicate base in map");
}

void testRoomTelemetry() {
    // Use an isolated map owned by this test. Never connect to a live driver.
    using openhouse::detail::Room;
    wchar_t name[80]{};
    const auto pid=GetCurrentProcessId();
    swprintf_s(name,L"Local\\PSVRP_Test_Room_%u",pid);
    check(openhouse::read(pid,name).empty(),"missing room");
    const auto file=CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,sizeof(Room),name);
    check(file && GetLastError()!=ERROR_ALREADY_EXISTS,"test mapping");
    auto* room=static_cast<Room*>(MapViewOfFile(file,FILE_MAP_WRITE,0,0,sizeof(Room)));
    check(room!=nullptr,"test mapping view");
    room->magic=0x4D52484Cu;
    room->version=1;
    room->seq=2;
    room->pid=pid;
    room->beat=openhouse::detail::now();
    room->count=3;
    strcpy_s(room->room,"room-42");
    for (int i=0;i<3;++i) sprintf_s(room->bases[i].serial,"LHB-%08X",unsigned(i+1));
    room->bases[0].visible=1;
    room->bases[1].origin=room->bases[1].placed=1;
    room->bases[2].visible=room->bases[2].placed=1;
    room->bases[2].sigma=.052;
    check(openhouse::read(pid,name,42).size()==3 && openhouse::read(pid,name,4).empty() &&
          openhouse::read(pid,name,41).empty(),"room metadata crossed universes");
    const auto bases=openhouse::read(pid,name);
    check(bases.size()==3 && bases[0].serial=="LHB-00000001" && bases[0].visible && !bases[0].uncertaintyMm &&
          !bases[1].visible && bases[1].origin && bases[1].uncertaintyMm==0. &&
          bases[2].uncertaintyMm==52.,"room states, unknown sigma or units");
    check(openhouse::read(pid+1,name).empty(),"foreign PID");
    const Room good=*room;
    auto reject=[&](const char* why,auto edit) {
        *room=good;
        edit(*room);
        check(openhouse::read(pid,name).empty(),why);
    };
    reject("seqlock write",[](Room& r){r.seq=3;});
    reject("bad magic",[](Room& r){r.magic=0;});
    reject("bad version",[](Room& r){r.version=2;});
    reject("closed mapping",[](Room& r){r.beat=0.;});
    reject("stale mapping",[](Room& r){r.beat-=10.;});
    reject("clock mismatch",[](Room& r){r.beat+=10.;});
    reject("invalid clock",[](Room& r){r.beat=std::numeric_limits<double>::quiet_NaN();});
    reject("too many bases",[](Room& r){r.count=17;});
    reject("duplicate serial",[](Room& r){r.bases[1]=r.bases[0];});
    reject("unbounded serial",[](Room& r){r.bases[0].serial[12]='0';});
    reject("invalid serial",[](Room& r){r.bases[0].serial[8]='X';});
    reject("invalid state",[](Room& r){r.bases[0].visible=2;});
    reject("negative uncertainty",[](Room& r){r.bases[2].sigma=-1.;});
    reject("non-finite uncertainty",[](Room& r){r.bases[2].sigma=std::numeric_limits<double>::infinity();});
    UnmapViewOfFile(room);
    CloseHandle(file);
    check(openhouse::read(pid,name).empty(),"reader retained a stale handle");
}
}

int main() try {
    testSession();
    testManualTargets();
    testManualMarker();
    testPhysicalSurvey();
    testApplyStationChanges();
    testLevelReference();
    testCancellation();
    testOrigin();
    testRoomTelemetry();
    std::puts("PASS alignment session: origin, station states, room telemetry, roster, ACK and lease");
    return 0;
} catch (const std::exception& e) {
    std::fprintf(stderr,"Alignment session: %s\n",e.what());
    return 1;
}
