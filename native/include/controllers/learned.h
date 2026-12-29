#pragma once
#include "profile.h"
#include <windows.h>
#include <charconv>
#include <cstring>
#include <string>
#include <vector>

namespace psvrp::controllers::learned {
using View=std::string_view;
inline constexpr size_t maxBytes=32768,maxComponents=96;

inline bool serial(std::wstring_view s) {
    return s.size()>4 && s.size()<=64 && s.starts_with(L"LHR-") &&
           s.find_first_not_of(L"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789",4)==s.npos;
}

// Drive-absolute local files only. No UNC, device paths, streams or dot segments.
inline bool absolute(std::wstring_view path) {
    if (path.size()<4 || path[1]!=L':' || (path[2]!=L'\\' && path[2]!=L'/') ||
        path.find_first_of(L":*?\"<>|",2)!=path.npos) return false;
    if (!(path[0]>=L'A' && path[0]<=L'Z') && !(path[0]>=L'a' && path[0]<=L'z')) return false;
    path.remove_prefix(3);
    for (;;) {
        const auto end=path.find_first_of(L"\\/");
        const auto part=path.substr(0,end);
        if (part.empty() || part.back()==L'.' || part.back()==L' ') return false;
        if (end==path.npos) return true;
        path.remove_prefix(end+1);
    }
}

inline bool name(View s) {
    return !s.empty() && s.size()<=127 && s.front()!='.' && s.back()!='.' &&
        s.find("..")==s.npos && s.find_first_not_of("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_.")==s.npos;
}
inline bool path(View s) {
    if (s.size()>191) return false;
    for (;;) {
        auto end=s.find('/');
        if (!name(s.substr(0,end))) return false;
        if (end==s.npos) return true;
        s.remove_prefix(end+1);
    }
}
inline bool displayName(View s) {
    return !s.empty() && s.size()<=127 && s.front()!=' ' && s.back()!=' ';
}
template<class T> bool number(View s,T& value,double low,double high) {
    if (s.empty()) return false;
    const auto end=s.data()+s.size();
    auto r=std::from_chars(s.data(),end,value);
    return r.ec==std::errc{} && r.ptr==end && value>=low && value<=high;
}

// Split the bounded document in place. Each view has a terminating NUL for
// OpenVR; the backing string is never resized after parsing starts.
struct Row {
    char* next;
    View field[10];
    size_t count;
    bool read(View tag,size_t minimum,size_t maximum) {
        count=0;
        for (;;) {
            if (count>=maximum || count>=std::size(field) || !*next) return false;
            char* start=next;
            next+=std::strcspn(start,"\t\n");
            field[count++]={start,static_cast<size_t>(next-start)};
            const char delimiter=*next;
            if (delimiter) *next++=0;
            if (delimiter!='\t') return count>=minimum && field[0]==tag;
        }
    }
};

struct Layout final : Profile {
    Layout() : Profile{} {}
    Layout(const Layout&)=delete;
    Layout& operator=(const Layout&)=delete;
    std::string text;
    std::array<vr::EVRControllerAxisType,vr::k_unControllerStateAxisCount> axisData{};
    std::vector<Component> controls;

    bool parse(int side,View expected) {
        if ((side!=0 && side!=1) || text.empty() || text.size()>maxBytes ||
            !MultiByteToWideChar(CP_UTF8,MB_ERR_INVALID_CHARS,text.data(),int(text.size()),nullptr,0)) return false;
        for (unsigned char c:text) if ((c<32 && c!='\t' && c!='\n') || c==127) return false;
        Row row{text.data()};
        const auto& f=row.field;
        if (!row.read("PSVRP_LAYOUT_V1",3,3) || f[1]!=expected || f[2]!=(side?"right":"left")) return false;
        if (!row.read("identity",9,9) || !displayName(f[1]) || !name(f[2]) || !path(f[3]) ||
            f[3].size()+expected.size()>=256 || !name(f[4]) || !displayName(f[6])) return false;
        const auto root="{"+std::string(f[4])+"}";
        if (!f[5].starts_with(root+"/input/") || !f[5].ends_with(".json") ||
            !path(f[5].substr(root.size()+7)) ||
            !name(f[7].starts_with(root)?f[7].substr(root.size()):f[7]) ||
            f[8]!=(side?"{psvrp_pro}/rendermodels/psvrp_learned_right":"{psvrp_pro}/rendermodels/psvrp_learned_left"))
            return false;
        id=L"learned";
        validSerial=serial;
        manufacturer=f[1].data();
        controllerType=label=f[2].data();
        registeredPrefix=f[3].data();
        resourceRoot=f[4].data();
        stockInput=f[5].data();
        auto& hand=sides[side];
        hand.modelNumber=f[6].data();
        hand.renderModel=f[7].data();
        hand.opticalModel=f[8].data();
        if (!row.read("geometry",10,10)) return false;
        for (int i=0;i<3;++i) if (!number(f[i+1],hand.grip[i],-1,1)) return false;
        auto& t=hand.tip;
        if (!number(f[4],t.x,-1,1) || !number(f[5],t.y,-1,1) || !number(f[6],t.z,-1,1) ||
            !number(f[7],t.pitch,-360,360) || !number(f[8],t.yaw,-360,360) || !number(f[9],t.roll,-360,360))
            return false;
        if (!row.read("axes",1,axisData.size()+1)) return false;
        for (size_t i=1;i<row.count;++i) {
            unsigned v{};
            if (!number(f[i],v,0,3)) return false;
            axisData[i-1]=vr::EVRControllerAxisType(v);
        }
        axes={axisData.data(),row.count-1};
        unsigned tracking{};
        if (!row.read("inputs",5,5) || !number(f[1],tracking,0,2) ||
            !number(f[3],inputs.triggerPress,0,1) || !number(f[4],inputs.triggerRelease,0,1)) return false;
        inputs.tracking=vr::EVRSkeletalTrackingLevel(tracking);
        if (f[2]!="-") {
            if (!f[2].starts_with("/output/") || !path(f[2].substr(8))) return false;
            inputs.haptic=f[2].data();
        }
        while (*row.next) {
            if (controls.size()>=maxComponents || !row.read("component",5,5) ||
                !f[1].starts_with("/input/") || !path(f[1].substr(7)) ||
                f[1].find_first_of("ABCDEFGHIJKLMNOPQRSTUVWXYZ")!=View::npos || f[1]=="/input/skeleton")
                return false;
            Component c{f[1].data(),Kind::Button};
            if (f[2]=="scalar") c.kind=Kind::Scalar;
            else if (f[2]=="axis") c.kind=Kind::Axis;
            else if (f[2]!="button") return false;
            if (!number(f[3],c.threshold,0,1)) return false;
            if (f[4]=="trigger") c.role=Role::Trigger;
            else if (f[4]=="stick_x") c.role=Role::StickX;
            else if (f[4]=="stick_y") c.role=Role::StickY;
            else if (f[4]!="none") return false;
            controls.push_back(c);
        }
        inputs.components=controls;
        return !controls.empty() && inputs.valid();
    }
};

inline std::shared_ptr<const Profile> load(const wchar_t* key,int side,View expected) {
    std::wstring file(32768,0);
    const auto n=GetEnvironmentVariableW(key,file.data(),DWORD(file.size()));
    if (!n || n>=file.size() || !absolute(std::wstring_view(file.data(),n))) return {};
    const wchar_t drive[]={file[0],L':',L'\\',0};
    if (GetDriveTypeW(drive)==DRIVE_REMOTE) return {};
    auto layout=std::make_shared<Layout>();
    layout->text.resize(maxBytes+1);
    HANDLE handle=CreateFileW(file.c_str(),GENERIC_READ,FILE_SHARE_READ,nullptr,OPEN_EXISTING,
                              FILE_FLAG_OPEN_REPARSE_POINT,nullptr);
    if (handle==INVALID_HANDLE_VALUE) return {};
    BY_HANDLE_FILE_INFORMATION info{};
    DWORD bytes{};
    const bool ok=GetFileType(handle)==FILE_TYPE_DISK && GetFileInformationByHandle(handle,&info) &&
        !(info.dwFileAttributes&(FILE_ATTRIBUTE_DIRECTORY|FILE_ATTRIBUTE_REPARSE_POINT)) &&
        !info.nFileSizeHigh && info.nFileSizeLow<=maxBytes &&
        ReadFile(handle,layout->text.data(),DWORD(layout->text.size()),&bytes,nullptr) && bytes==info.nFileSizeLow;
    CloseHandle(handle);
    if (!ok) return {};
    layout->text.resize(bytes);
    if (!layout->parse(side,expected)) return {};
    return layout;
}
} // namespace psvrp::controllers::learned
