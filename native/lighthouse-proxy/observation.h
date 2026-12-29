#pragma once

#include "controllers/profile.h"
#include <windows.h>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstring>
#include <filesystem>
#include <map>
#include <mutex>
#include <set>
#include <string>
#include <thread>

namespace psvrp::lighthouse {

// Only the backend sees the observing ports. The persistent hands, dashboard
// and origin create their own components through the original OpenVR APIs.
class ControllerObservation {
    using Container=vr::PropertyContainerHandle_t;
    using Kind=controllers::Kind;
    struct Record {
        std::string serial;
        std::map<std::string,std::string> properties;
        std::map<std::string,std::string> components;
        bool dirty=false;
    };
    static constexpr size_t maxDevices=vr::k_unMaxTrackedDeviceCount;
    std::filesystem::path directory;
    std::mutex lock;
    std::condition_variable changed;
    std::thread writer;
    std::atomic<bool> active=false;
    bool pending=false,stopping=false;
    // Activate may run inside TrackedDeviceAdded, or only after it returns.
    // Keep bounded staging by container. Publication requires both a serial
    // and a successful registration of that exact serial as a controller.
    std::map<Container,Record> records;
    std::set<std::string> accepted;

    static std::string canonical(const char* text) {
        if (!text) return {};
        std::string s;
        for (;*text;++text) {
            if (s.size()>=64) return {};
            const char c=*text;
            if (c>='a' && c<='z') s+=char(c-'a'+'A');
            else if ((c>='A' && c<='Z') || (c>='0' && c<='9') || (s.size()==3 && c=='-')) s+=c;
            else return {};
        }
        return s.size()>4 && s.starts_with("LHR-") ? s : std::string{};
    }
    static const char* property(vr::ETrackedDeviceProperty prop) {
        using namespace vr;
        switch (prop) {
            case Prop_ControllerType_String: return "type";
            case Prop_ManufacturerName_String: return "manufacturer";
            case Prop_ModelNumber_String: return "model";
            case Prop_RegisteredDeviceType_String: return "registered";
            case Prop_ResourceRoot_String: return "root";
            case Prop_RenderModelName_String: return "render";
            case Prop_InputProfilePath_String: return "profile";
            case Prop_ControllerRoleHint_Int32: return "role";
            case Prop_Axis0Type_Int32: return "axis0";
            case Prop_Axis1Type_Int32: return "axis1";
            case Prop_Axis2Type_Int32: return "axis2";
            case Prop_Axis3Type_Int32: return "axis3";
            case Prop_Axis4Type_Int32: return "axis4";
            default: return nullptr;
        }
    }
    static std::string value(const vr::PropertyWrite_t& p) {
        if (p.writeType!=vr::PropertyWrite_Set || !p.pvBuffer) return {};
        if (p.prop==vr::Prop_ControllerRoleHint_Int32 ||
            (p.prop>=vr::Prop_Axis0Type_Int32 && p.prop<=vr::Prop_Axis4Type_Int32)) {
            if (p.unTag!=vr::k_unInt32PropertyTag || p.unBufferSize!=sizeof(int32_t)) return {};
            int32_t number;
            std::memcpy(&number,p.pvBuffer,sizeof(number));
            return std::to_string(number);
        }
        if (p.unTag!=vr::k_unStringPropertyTag || !p.unBufferSize || p.unBufferSize>513) return {};
        const auto* s=static_cast<const char*>(p.pvBuffer);
        const auto n=strnlen(s,p.unBufferSize);
        if (!n || n==p.unBufferSize || *s=='/') return {};
        // OpenVR resource names are relative. Never include absolute paths,
        // control characters or extra TSV fields in a snapshot.
        for (size_t i=0;i<n;++i)
            if (static_cast<unsigned char>(s[i])<32 || s[i]==127 || s[i]==':' || s[i]=='\\') return {};
        return {s,n};
    }
    Record* record(Container c) {
        if (!c || (records.size()>=maxDevices && !records.contains(c))) return nullptr;
        return &records[c];
    }
    void notify(Record& row) {
        if (row.serial.empty() || !accepted.contains(row.serial) ||
            (row.properties.empty() && row.components.empty())) return;
        row.dirty=pending=true;
        changed.notify_one();
    }
    static void identify(Record& row,const std::string& serial) {
        if (serial.empty() || serial==row.serial) return;
        if (!row.serial.empty()) row={}; // A recycled container cannot donate fields to its successor.
        row.serial=serial;
    }
    void publish(const Record& row) const noexcept try {
        std::string text="PSVRP_OBS_V1\t"+row.serial+"\n";
        for (const auto& [name,data]:row.properties) text+="property\t"+name+"\t"+data+"\n";
        for (const auto& [path,data]:row.components) text+="component\t"+data+"\n";
        if (text.size()>32768) return;
        const auto target=directory/(row.serial+".tsv");
        const auto tmp=directory/(row.serial+"."+std::to_string(GetCurrentProcessId())+".tmp");
        std::error_code ec;
        std::filesystem::create_directories(directory,ec);
        if (ec) return;
        const auto handle=CreateFileW(tmp.c_str(),GENERIC_WRITE,0,nullptr,CREATE_NEW,FILE_ATTRIBUTE_NORMAL,nullptr);
        if (handle==INVALID_HANDLE_VALUE) return;
        DWORD written=0;
        const bool ok=WriteFile(handle,text.data(),DWORD(text.size()),&written,nullptr) && written==text.size();
        CloseHandle(handle);
        if (!ok || !MoveFileExW(tmp.c_str(),target.c_str(),MOVEFILE_REPLACE_EXISTING)) DeleteFileW(tmp.c_str());
    } catch (...) {} // Diagnostics are best effort, including on read-only filesystems.
    void work() noexcept try {
        std::unique_lock guard(lock);
        for (;;) {
            changed.wait(guard,[this]{return stopping || pending;});
            if (!stopping) changed.wait_for(guard,std::chrono::milliseconds(100),[this]{return stopping;});
            pending=false;
            for (auto& [container,row]:records) if (row.dirty) {
                row.dirty=false;
                auto snapshot=row;
                guard.unlock();
                publish(snapshot);
                guard.lock();
            }
            if (stopping && !pending) return;
        }
    } catch (...) {}
public:
    ~ControllerObservation() { close(); }
    bool enabled() const { return active.load(std::memory_order_relaxed); }
    bool open() noexcept try {
        wchar_t path[2048];
        const auto n=GetEnvironmentVariableW(L"PSVRP_FUSION_LEARN",path,DWORD(std::size(path)));
        if (!n || n>=std::size(path)) return false;
        directory=path;
        if (!directory.is_absolute()) return false;
        pending=stopping=false;
        writer=std::thread(&ControllerObservation::work,this);
        active=true;
        return true;
    } catch (...) { return false; }
    void close() noexcept {
        if (!active.exchange(false)) return;
        {
            std::lock_guard guard(lock);
            stopping=true;
            changed.notify_one();
        }
        writer.join();
        records.clear();
        accepted.clear();
    }
    void added(const char* serial) noexcept try {
        if (!enabled()) return;
        const auto id=canonical(serial);
        if (id.empty()) return;
        std::lock_guard guard(lock);
        if (accepted.size()>=maxDevices || !accepted.insert(id).second) return;
        for (auto& [container,row]:records) if (row.serial==id) notify(row);
    } catch (...) {}
    void container(Container c,vr::IVRProperties* props,const char* known) noexcept try {
        if (!enabled() || !c) return;
        char serial[65]{};
        if (!known) {
            vr::PropertyRead_t read{vr::Prop_SerialNumber_String,serial,sizeof(serial)};
            if (props->ReadPropertyBatch(c,&read,1)!=vr::TrackedProp_Success ||
                read.eError!=vr::TrackedProp_Success || read.unTag!=vr::k_unStringPropertyTag ||
                serial[sizeof(serial)-1]) return;
            known=serial;
        }
        const auto id=canonical(known);
        if (id.empty()) return;
        std::lock_guard guard(lock);
        if (auto* row=record(c); row && row->serial!=id) {
            identify(*row,id);
            notify(*row);
        }
    } catch (...) {}
    void properties(Container c,const vr::PropertyWrite_t* data,uint32_t n) noexcept try {
        if (!enabled() || !data || !c || n>1024) return;
        std::lock_guard guard(lock);
        auto* row=record(c);
        if (!row) return;
        bool update=false;
        for (uint32_t i=0;i<n;++i) if (data[i].prop==vr::Prop_SerialNumber_String) {
            const auto id=canonical(value(data[i]).c_str());
            if (!id.empty() && id!=row->serial) { identify(*row,id); update=true; }
        }
        for (uint32_t i=0;i<n;++i) if (const auto name=property(data[i].prop)) {
            auto fresh=value(data[i]);
            if (fresh.empty()) continue;
            if (row->properties[name]!=fresh) {
                row->properties[name]=std::move(fresh);
                update=true;
            }
        }
        if (update) notify(*row);
    } catch (...) {}
    void component(Container c,Kind kind,const char* name,int level) noexcept try {
        if (!enabled() || !name) return;
        const auto n=strnlen(name,193);
        if (!n || n>192) return;
        const std::string_view path(name,n);
        if (!path.starts_with(kind==Kind::Haptic?"/output/":"/input/") ||
            path.find_first_not_of("/_-0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ.")!=path.npos)
            return;
        std::string data;
        switch (kind) {
            case Kind::Button: data="button"; break;
            case Kind::Scalar: data="scalar"; break;
            case Kind::Axis: data="axis"; break;
            case Kind::Haptic: data="haptic"; break;
            case Kind::Skeleton: data="skeleton"; break;
        }
        data+='\t';
        data+=path;
        if (kind==Kind::Skeleton) data+="\t"+std::to_string(level);
        std::lock_guard guard(lock);
        if (auto* row=record(c); row && row->components.size()<96 &&
            row->components.emplace(name,std::move(data)).second) notify(*row);
    } catch (...) {}
};
} // namespace psvrp::lighthouse
