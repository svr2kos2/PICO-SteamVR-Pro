#include "../lighthouse-proxy/fusion_selection.h"
#include "hand_skeleton.h"
#include "controllers/registry.h"
#include <cstdio>
#include <filesystem>
#include <fstream>
#include <format>
#include <limits>
#include <map>

namespace {
using psvrp::lighthouse::FusionSelection;
constexpr auto& leftGrip=psvrp::controllers::index.sides[0].grip;
constexpr auto& rightGrip=psvrp::controllers::index.sides[1].grip;

void check(bool pass,const char* reason) {
    if (!pass) throw std::runtime_error(reason);
}

namespace ctl=psvrp::controllers;

// Read only the header to supply the expected serial, as the session launcher
// would. Leave all layout parsing and pair validation to the real registry.
void compareFile(int side,const std::filesystem::path& file) {
    const auto path=std::filesystem::absolute(file).lexically_normal();
    check(ctl::learned::absolute(path.native()),"expected a local layout file");
    char header[128]{};
    std::ifstream input(path,std::ios::binary);
    ctl::learned::Row row{header};
    check(input.getline(header,sizeof(header)) && row.read("PSVRP_LAYOUT_V1",3,3) &&
          row.field[2]==(side?"right":"left"),side?"invalid right layout header":"invalid left layout header");
    const std::wstring serial(row.field[1].begin(),row.field[1].end());
    check(ctl::learned::serial(serial) && SetEnvironmentVariableW(ctl::serialKeys[side],serial.c_str()) &&
          SetEnvironmentVariableW(ctl::profileKeys[side],L"learned") &&
          SetEnvironmentVariableW(ctl::layoutKeys[side],path.c_str()),"invalid serial or layout path");
}

std::string compareIndex(int side,const ctl::Profile& learned,bool assetsOnly=false) {
    const auto& stock=ctl::index;
    const auto& a=stock.sides[side];
    const auto& b=learned.sides[side];
    std::string changes;
    size_t count=0;
    auto diff=[&](std::string_view field,auto expected,auto actual) {
        const auto before=std::format("{}",expected),after=std::format("{}",actual);
        if (before!=after) {
            changes+=std::format("  {}  index={}  learned={}\n",field,before,after);
            ++count;
        }
    };
    diff("manufacturer",stock.manufacturer,learned.manufacturer);
    diff("controllerType",stock.controllerType,learned.controllerType);
    diff("registeredPrefix",stock.registeredPrefix,learned.registeredPrefix);
    diff("resourceRoot",stock.resourceRoot,learned.resourceRoot);
    diff("stockInput",stock.stockInput,learned.stockInput);
    diff("modelNumber",a.modelNumber,b.modelNumber);
    diff("renderModel",a.renderModel,b.renderModel);
    if (std::strcmp(a.opticalModel,b.opticalModel))
        changes+=std::format("  opticalModel (local alias, excluded)  index={}  learned={}\n",a.opticalModel,b.opticalModel);
    for (int i=0;i<3;++i) diff(std::format("grip.{}","xyz"[i]),a.grip[i],b.grip[i]);
    diff("tip.x",a.tip.x,b.tip.x);
    diff("tip.y",a.tip.y,b.tip.y);
    diff("tip.z",a.tip.z,b.tip.z);
    diff("tip.pitch",a.tip.pitch,b.tip.pitch);
    diff("tip.yaw",a.tip.yaw,b.tip.yaw);
    diff("tip.roll",a.tip.roll,b.tip.roll);
    for (size_t i=0;i<stock.axes.size() || i<learned.axes.size();++i) {
        auto axis=[&](auto values) { return i<values.size()?std::to_string(int(values[i])):"<absent>"; };
        diff(std::format("axes[{}]",i),axis(stock.axes),axis(learned.axes));
    }
    const auto& x=stock.inputs;
    const auto& y=learned.inputs;
    if (assetsOnly) changes+="  tracking: not declared in assets (excluded)\n";
    else diff("tracking",int(x.tracking),int(y.tracking));
    diff("haptic",x.haptic?x.haptic:"-",y.haptic?y.haptic:"-");
    diff("triggerPress",x.triggerPress,y.triggerPress);
    diff("triggerRelease",x.triggerRelease,y.triggerRelease);
    std::map<std::string_view,std::array<const ctl::Component*,2>> byPath;
    for (auto& c:x.components) byPath[c.path][0]=&c;
    for (auto& c:y.components) byPath[c.path][1]=&c;
    auto describe=[](const ctl::Component* c)->std::string {
        if (!c) return "<absent>";
        constexpr const char* kinds[]{"button","scalar","axis","skeleton","haptic"};
        constexpr const char* roles[]{"none","trigger","stick_x","stick_y"};
        return std::format("(kind={}, threshold={}, role={})",kinds[int(c->kind)],c->threshold,roles[int(c->role)]);
    };
    for (auto& [path,pair]:byPath) diff(path,describe(pair[0]),describe(pair[1]));
    return std::format("{}  components(index={}, learned={})  differences={}\n{}",
        side?"right":"left",x.components.size(),y.components.size(),count,changes);
}

void compareRegression() {
    auto p=ctl::index;
    std::vector<ctl::Component> controls(p.inputs.components.rbegin(),p.inputs.components.rend());
    p.inputs.components=controls;
    check(compareIndex(0,p).find("differences=0\n")!=std::string::npos,"order changed component comparison");
    controls.front().threshold=.125f;
    controls.back().path="/input/extra/click";
    p.sides[0].tip.yaw+=1;
    p.inputs.haptic=nullptr;
    const auto diff=compareIndex(0,p);
    check(diff.find("differences=5\n")!=diff.npos && diff.find("tip.yaw")!=diff.npos &&
          diff.find("threshold=0.125")!=diff.npos && diff.find("/input/extra/click")!=diff.npos &&
          diff.find("/input/system/click")!=diff.npos && diff.find("haptic")!=diff.npos,"missing profile differences");
}

std::string layout(std::string serial="LHR-X7",std::string side="left") {
    return "PSVRP_LAYOUT_V1\t"+serial+"\t"+side+"\n"
        "identity\tTest Maker\tstick\tvendor/stick\tvendor\t{vendor}/input/v1/stick.json\t"
        "Test 手柄\t{vendor}stick_"+side+"\t{psvrp_pro}/rendermodels/psvrp_learned_"+side+"\n"
        "geometry\t0.01\t-0.02\t0.03\t0\t-0.04\t0.05\t-35\t4\t2\n"
        "axes\t2\t3\ninputs\t1\t/output/buzz\t0.65\t0.50\n"
        "component\t/input/t/click\tbutton\t0\ttrigger\n"
        "component\t/input/t/value\tscalar\t0.1\ttrigger\n"
        "component\t/input/pad/x\taxis\t0.15\tstick_x\n"
        "component\t/input/pad/y\taxis\t0.15\tstick_y\n";
}
std::string replace(std::string s,std::string_view from,std::string_view to) {
    return s.replace(s.find(from),from.size(),to);
}
void malformedLayouts() {
    using namespace ctl::learned;
    check(serial(L"LHR-A") && serial(L"LHR-"+std::wstring(60,L'9')) && !serial(L"LHR-") &&
          !serial(L"LHR-a") && !serial(L"LHR-A/") && !serial(L"LHR-"+std::wstring(61,L'9')),"serial limits");
    for (auto file:{L"layout.tsv",L"C:layout.tsv",L"C:\\test\\..\\layout",L"C:\\test:alternate",
                    L"\\\\server\\dir\\layout",L"\\\\?\\C:\\file",L"\\\\.\\pipe\\layout"})
        check(!absolute(file),"unsafe layout file");
    for (const auto& [from,to]:std::initializer_list<std::pair<std::string_view,std::string_view>>{
        {"V1","V2"},{"X7","X8"},{"left","right"},{"Test Maker",""},{"Test Maker","\xff"},
        {"Maker","\r"},{"Maker",std::string_view("\0",1)},{"vendor/stick","vendor/../x"},
        {"{vendor}/input","{other}/input"},{"v1/stick","../stick"},{".json",".exe"},
        {"{vendor}stick_left","{vendor}../file"},{"psvrp_learned_left","psvrp_learned_right"},
        {"0.01","nan"},{"-0.02","-inf"},{"0.03","2"},{"-35","361"},{"-35","-35x"},
        {"axes\t2","axes\t4"},{"axes\t2","axes\t1\t2\t3\t0\t0"},{"inputs\t1","inputs\t3"},
        {"/output/buzz","/input/buzz"},{"0.50","0.65"},{"button","pose"},{"trigger","unknown"},
        {"stick_y","none"},{"stick_x","stick_y"},{"t/click","pad/y"},{"t/click","skeleton/left"},
        {"t/click","psvrp_claim/click"},{"t/click","../escape"},{"t/click","/click"},
        {"t/click","T/click"},{"0.15","-0.01"},{"0.15","1.1"},{"geometry","geometry\t0"}
    }) {
        Layout bad{};
        bad.text=replace(layout(),from,to);
        check(!bad.parse(0,"LHR-X7"),"unsafe learned layout");
    }
    Layout minimal{};
    minimal.text=replace(replace(layout(),"axes\t2\t3","axes"),"/output/buzz","-");
    minimal.text.resize(minimal.text.find("component"));
    Layout empty{};
    empty.text=minimal.text;
    check(!empty.parse(0,"LHR-X7"),"empty controller layout");
    minimal.text+="component\t/input/a/click\tbutton\t0\tnone";
    check(minimal.parse(0,"LHR-X7") && minimal.axes.empty() && !minimal.inputs.haptic,"optional axes and haptics");
    Layout shared{};
    shared.text=replace(layout(),"{vendor}stick_left","stick");
    check(shared.parse(0,"LHR-X7") && !std::strcmp(shared.sides[0].renderModel,"stick"),"shared render model");
    Layout full{};
    full.text=layout();
    for (size_t i=4;i<=maxComponents;++i)
        full.text+="component\t/input/b"+std::to_string(i)+"/click\tbutton\t0\tnone\n";
    check(!full.parse(0,"LHR-X7"),"unbounded component count");
}

struct TempLayout {
    wchar_t file[MAX_PATH]{};
    explicit TempLayout(int side) {
        wchar_t dir[MAX_PATH]{};
        const auto n=GetTempPathW(MAX_PATH,dir);
        check(n && n<MAX_PATH && GetTempFileNameW(dir,L"pvr",0,file),"create temporary layout");
        check(SetEnvironmentVariableW(ctl::layoutKeys[side],file) &&
              SetEnvironmentVariableW(ctl::profileKeys[side],L"learned"),"select temporary layout");
    }
    ~TempLayout() { DeleteFileW(file); }
    void write(const std::string& data) const {
        std::ofstream stream(std::filesystem::path(file),std::ios::binary);
        stream<<data;
        stream.close();
        check(stream.good(),"write temporary layout");
    }
};
void learnedSession() {
    TempLayout left(0),right(1);
    SetEnvironmentVariableW(ctl::serialKeys[0],L"LHR-X7");
    SetEnvironmentVariableW(ctl::serialKeys[1],L"LHR-X8");
    left.write(layout());
    check(ctl::requested().mask==1,"empty right file disabled left hand");
    const auto second=layout("LHR-X8","right");
    right.write(second);
    auto session=ctl::requested();
    check(session.mask==3 && session.devices[0].profile!=session.devices[1].profile,"paired learned profiles");
    auto selected=session.devices[0];
    std::weak_ptr<const ctl::Profile> owner=selected.owner;
    session={};
    left.write(std::string(ctl::learned::maxBytes+1,'a'));
    check(ctl::requested().mask==2,"oversized file or stale session cache");
    check(!owner.expired() && selected.profile==selected.owner.get(),"learned profile lifetime");
    const auto& p=*selected.profile;
    check(p.id==L"learned" && p.validSerial(L"LHR-X7") && !strcmp(p.manufacturer,"Test Maker") &&
          !strcmp(p.label,"stick") && !strcmp(p.sides[0].modelNumber,"Test 手柄") && !p.sides[1].modelNumber &&
          p.sides[0].grip[1]==-.02 && p.sides[0].tip.pitch==-35 && p.axes[1]==vr::k_eControllerAxis_Trigger &&
          !strcmp(p.inputs.haptic,"/output/buzz") && p.inputs.components.size()==4 && p.inputs.valid() &&
          p.inputs.components[3].role==ctl::Role::StickY && !strcmp(p.inputs.components[3].path,"/input/pad/y"),
          "learned profile content or dangling storage");
    selected={};
    check(owner.expired(),"learned profile retained globally");
    left.write(layout());
    right.write(replace(second,"v1/stick","v2/stick"));
    check(!ctl::requested().mask,"cross-family learned controllers");
    right.write(layout("LHR-X7","right"));
    SetEnvironmentVariableW(ctl::serialKeys[1],L"LHR-X7");
    check(!ctl::requested().mask,"duplicate learned serial");
    SetEnvironmentVariableW(ctl::serialKeys[1],L"LHR-89ABCDEF");
    SetEnvironmentVariableW(ctl::profileKeys[1],L"index");
    check(!ctl::requested().mask,"mixed static and learned family");
    SetEnvironmentVariableW(ctl::layoutKeys[0],nullptr);
    auto indexOnly=ctl::requested();
    check(indexOnly.mask==2 && indexOnly.devices[1].profile==&ctl::index && !indexOnly.devices[1].owner,
          "missing learned layout affected static controller");
}

vr::DriverPose_t pose(double x=0,double y=0,double z=0) {
    auto p=FusionSelection::palm(nullptr);
    p.poseIsValid=true;
    p.result=vr::TrackingResult_Running_OK;
    p.vecPosition[0]=x; p.vecPosition[1]=y; p.vecPosition[2]=z;
    return p;
}

void opticalRoot() {
    psvrp::hands::Hand hand{};
    hand.valid=0x03ffffff;
    for (auto& joint:hand.joints) joint.qw=1;
    hand.joints[0]={.25f,1.25f,-.5f,0,.71f,0,.71f};
    pvr::HandBones bones;
    check(pvr::handSkeleton(hand,true,bones),"invalid hand fixture");
    auto p=FusionSelection::palm(&hand);
    check(p.deviceIsConnected && p.poseIsValid && p.result==vr::TrackingResult_Running_OK &&
          p.vecPosition[0]==.25 && p.vecPosition[1]==1.25 && p.vecPosition[2]==-.5 &&
          p.qWorldFromDriverRotation.w==1 && p.qDriverFromHeadRotation.w==1 &&
          std::abs(p.qRotation.w-std::sqrt(.5))<1e-6 && p.qRotation.w==p.qRotation.y,
          "PICO palm root or quaternion convention changed");
    const auto lost=FusionSelection::palm(nullptr);
    check(lost.deviceIsConnected && !lost.poseIsValid && lost.result==vr::TrackingResult_Running_OutOfRange,
          "optical loss disconnected the persistent role");
    hand.valid^=1u<<21;
    check(!FusionSelection::palm(&hand).poseIsValid,"partial hand");
    hand.valid=0x03ffffff;
    hand.joints[0].qw=std::numeric_limits<float>::quiet_NaN();
    check(!FusionSelection::palm(&hand).poseIsValid,"non-finite palm");
}

void gripAndTiming() {
    FusionSelection left,right;
    auto physical=pose();
    // A single point 96.149 mm from the left grip and 103.851 mm from
    // the right. Comparing to the controller origin would miss both.
    const auto palm=pose(-.100,.003715,.075948);
    for (const auto t:{0,44,45}) {
        check(left.update(leftGrip,physical,palm,false,t)==(t==45),"left pickup delay");
        check(!right.update(rightGrip,physical,palm,false,t),"right used left grip");
        check(left.held()==(t==45) && !right.held(),"independent grip evidence");
    }
    const auto loose=pose(-.13,.003715,.075948);
    const auto farPalm=pose(.3);
    check(left.update(leftGrip,physical,loose,false,200),"release radius");
    check(left.update(leftGrip,physical,farPalm,false,201),"early release");
    check(left.update(leftGrip,physical,loose,false,300),"release did not cancel");
    check(left.update(leftGrip,physical,farPalm,false,301),"inherited earlier release");
    check(left.update(leftGrip,physical,farPalm,false,400),"release before 100 ms");
    check(!left.update(leftGrip,physical,farPalm,false,401),"release after 100 ms");
    check(!left.held(),"grip survived release");
    check(!left.update(leftGrip,physical,palm,false,402),"early pickup");
    check(!left.update(leftGrip,physical,loose,false,430),"pickup did not cancel");
    check(!left.update(leftGrip,physical,palm,false,450),"inherited earlier pickup");
    check(right.update(rightGrip,physical,farPalm,true,450),"active input must win immediately");
    check(right.held() && !left.held(),"button pickup was not hand-specific");
    check(!left.update(leftGrip,physical,farPalm,false,451),"sides interfered");
    check(right.update(rightGrip,physical,farPalm,true,800),"held button lost");
    check(right.update(rightGrip,physical,farPalm,false,801),"immediate release on button up");
    check(right.held(),"button release skipped separation delay");
    check(!right.update(rightGrip,physical,farPalm,false,901),"not released after button up");
    check(!right.held(),"button pickup latched after separation");
}

void alternateGrip() {
    // A test-only grip outside the Index pickup radius. No change to the
    // selector itself or to the set of supported devices is required.
    const psvrp::controllers::Grip grip{.3,.01,0};
    const auto palm=pose(.3,.01,0);
    FusionSelection custom,stock;
    for (auto t:{0,45}) {
        check(custom.update(grip,pose(),palm,false,t)==(t==45),"profile grip ignored");
        check(!stock.update(leftGrip,pose(),palm,false,t),"profile leaked into another hand");
    }
}

void fallbackGrip() {
    FusionSelection selected;
    auto physical=pose();
    const auto missing=FusionSelection::palm(nullptr);
    const auto nearPalm=pose();
    const auto loose=pose(-.13,.003715,.075948);
    const auto farPalm=pose(.3);
    const auto step=[&](uint64_t ms,const vr::DriverPose_t& palm,bool pressed,bool index,bool held) {
        check(selected.update(leftGrip,physical,palm,pressed,ms)==index,"fallback pose source");
        check(selected.held()==held,"fallback grip state");
    };
    check(!selected.held(),"initial grip");
    step(0,nearPalm,false,false,false);
    step(44,missing,false,true,false);
    step(1000,missing,false,true,false);
    step(1001,nearPalm,false,true,false);
    step(1045,nearPalm,false,true,false);
    step(1046,loose,false,true,false); // Keep Index pose without inferring a pickup.
    step(1200,loose,false,true,false);
    step(1201,farPalm,false,true,false);
    step(1280,nearPalm,false,true,false); // A pending release cannot shorten pickup.
    step(1324,nearPalm,false,true,false);
    step(1325,nearPalm,false,true,true);

    step(1326,farPalm,false,true,true);
    step(1425,missing,false,true,true); // Losing sight cancels the separation.
    step(2000,missing,false,true,true);
    step(2001,farPalm,false,true,true);
    step(2100,farPalm,false,true,true);
    step(2101,farPalm,false,false,false);
    step(2102,missing,false,true,false);
    step(2103,missing,true,true,true);
    step(2104,missing,false,true,true);
    physical.deviceIsConnected=false;
    step(2105,missing,true,false,false);
    physical.deviceIsConnected=true;
    step(2106,missing,false,true,false);
    step(2107,nearPalm,false,true,false);
    step(2000,nearPalm,false,true,false); // Restart both timers on clock rollback.
    step(2044,nearPalm,false,true,false);
    step(2045,nearPalm,false,true,true);
    step(2046,farPalm,false,true,true);
    step(1900,farPalm,false,true,true);
    step(1999,farPalm,false,true,true);
    step(2000,farPalm,false,false,false);
}

void transforms() {
    // Independent known result for world Z+90, body X+90, head Y-90.
    // The resulting device axes are +X,+Z,-Y at (.25,.875,-.125).
    auto p=pose(1,.5,-.25);
    const auto s=std::sqrt(.5);
    p.qWorldFromDriverRotation={s,0,0,s};
    p.vecWorldFromDriverTranslation[0]=.5;
    p.vecWorldFromDriverTranslation[1]=-.25;
    p.vecWorldFromDriverTranslation[2]=.125;
    p.qRotation={s,s,0,0};
    p.qDriverFromHeadRotation={s,0,-s,0};
    p.vecDriverFromHeadTranslation[0]=.125;
    p.vecDriverFromHeadTranslation[2]=.25;
    const auto palm=pose(.253851,.799052-.09,-.121285);
    FusionSelection select;
    check(!select.update(rightGrip,p,palm,false,10) && select.update(rightGrip,p,palm,false,55),
          "handgrip did not rotate with the full transform");
    p.qRotation={};
    check(select.update(rightGrip,p,palm,false,60) && !select.update(rightGrip,p,palm,false,160),
          "malformed rotation left physical control active");
    check(!select.held(),"invalid grip transform retained pickup");
}

void lossAndReconnect() {
    FusionSelection select;
    auto physical=pose();
    const auto missing=FusionSelection::palm(nullptr);
    const auto nearPalm=pose();
    check(select.update(leftGrip,physical,missing,false,100),"hand loss should favor Index");
    physical.poseIsValid=false;
    check(select.update(leftGrip,physical,missing,false,101),"both lost, connected Index");
    check(select.update(leftGrip,physical,nearPalm,false,102),"momentary Index loss");
    check(!select.held(),"lost controller created grip evidence");
    physical.poseIsValid=true;
    check(select.update(leftGrip,physical,nearPalm,false,135),"recovered Index");
    physical.result=vr::TrackingResult_Running_OutOfRange;
    check(select.update(leftGrip,physical,nearPalm,false,136) &&
          !select.update(leftGrip,physical,nearPalm,false,236),"sustained Index loss");
    physical.result=vr::TrackingResult_Running_OK;
    check(select.update(leftGrip,physical,nearPalm,true,237),"physical force during debounce");
    physical.deviceIsConnected=false;
    check(!select.update(leftGrip,physical,nearPalm,true,238),"stuck press after disconnect");
    check(!select.held(),"disconnected controller retained grip evidence");
    check(!select.update(leftGrip,physical,missing,false,239),"no source when both absent");
    physical.deviceIsConnected=true;
    check(!select.update(leftGrip,physical,nearPalm,false,240),"retained selection on reconnect");
    check(select.update(leftGrip,physical,nearPalm,false,285),"no pickup after reconnect");
}
} // namespace

int wmain(int argc,wchar_t** argv) try {
    if (argc!=1) {
        const bool assetsOnly=std::wstring_view(argv[1])==L"--compare-assets";
        check(argc==4 && (assetsOnly || std::wstring_view(argv[1])==L"--compare"),
              "usage: fusion_selection [--compare|--compare-assets left.tsv right.tsv]");
        compareFile(0,argv[2]);
        compareFile(1,argv[3]);
        const auto session=ctl::requested();
        check(session.mask!=1,"right learned layout rejected");
        check(session.mask!=2,"left learned layout rejected");
        check(session.mask==3,"invalid layouts, duplicate serials or incompatible controller families");
        for (int side=0;side<2;++side)
            std::fputs(compareIndex(side,*session.devices[side].profile,assetsOnly).c_str(),stdout);
        return 0;
    }
    compareRegression();
    malformedLayouts();
    learnedSession();
    opticalRoot();
    gripAndTiming();
    alternateGrip();
    fallbackGrip();
    transforms();
    lossAndReconnect();
    std::puts("PASS fusion selection: learned layouts, lifetime, palm, grip, timing, independent hands and tracking loss");
    return 0;
} catch (const std::exception& e) {
    std::fprintf(stderr,"Index fusion selection: %s\n",e.what());
    return 1;
}
