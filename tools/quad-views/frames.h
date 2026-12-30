#pragma once
#include "geometry.h"
#include <windows.h>
#include <cstdio>

namespace psvrp_quad {
// Both peers are Windows x64. Only the D3D11 path matches raw DXGI handles.
struct Frame {
    uint64_t serial{}, tick{}, gazeNs{}, handle[4]{};
    uint64_t fence{},read{}; // D3D11 reader fence key and driver-signaled value.
    pvr1::Crop crop[2]{};
    Region region[2]{};
    uint32_t pid{},render{};
};
enum class Api : uint32_t { dx11,dx12,vulkan };
struct Inset {
    uint64_t ready{};
    uint32_t slot{};
};
// Only valid while forwarding one xrEndFrame. SteamVR owns both wide images.
// Named detail resources are scoped to this server, application and session.
struct CopyFrame {
    uint64_t session{}, serial{}, tick{}, gazeNs{};
    uint32_t pid{};
    Api api{};
    Inset image[2]{};
    pvr1::Crop crop[2]{};
    Region region[2]{};
    uint32_t packed{}, consumed{}, render{};
};
// Both eyes carry this tag for application-projected rectangles. Derive
// the Atlas encoder crop from the focus UV at the receiver in that case.
constexpr pvr1::Crop appProjection{0x31564f46,0}; // FOV1
inline bool validAppRegion(const Region& r) noexcept {
    const auto axis=[](float origin,float size,float focus) {
        return validAppAxis(origin,size) &&
               focus>=0 && focus<=1 && focus>=origin && focus<=origin+size;
    };
    return axis(r.x,r.width,r.u) && axis(r.y,r.height,r.v);
}
template<class T>
inline bool validProjection(const T& frame,uint32_t render) noexcept {
    if(frame.render!=render || frame.gazeNs>INT64_MAX)return false;
    if(frame.crop[0].x==appProjection.x || frame.crop[1].x==appProjection.x)
        return frame.crop[0].x==appProjection.x && frame.crop[1].x==appProjection.x &&
               !frame.crop[0].y && !frame.crop[1].y &&
               validAppRegion(frame.region[0]) && validAppRegion(frame.region[1]);
    return render ? validRegion(frame.region[0],render) && validRegion(frame.region[1],render)
                  : frame.crop[0].valid() && frame.crop[1].valid();
}
constexpr unsigned slotCount=12, producerFence=slotCount, consumerFence=slotCount+1;
inline void resourceName(wchar_t (&s)[112],DWORD owner,DWORD pid,uint64_t session,unsigned index){
    swprintf_s(s,L"Local\\PSVRP_Q5_%lu_%lu_%llu_%u",owner,pid,session,index);
}

// One driver writer, multiple layer readers. Only the HMD-local ray is
// needed for a dynamic projection. The layer never opens PIN1 or PVR1.
struct Gaze {
    uint64_t ns;
    uint32_t tick;
    float direction[3];
};
struct GazeSlot {
    using Words=std::array<uint32_t,6>;
    uint32_t sequence;
    Words words;
    // Separate from the frame lock: a pending texture fence cannot delay
    // xrLocateViews or a SteamVR tracking update.
    void store(Gaze ray) noexcept {
        const auto copy=std::bit_cast<Words>(ray);
        const auto odd=pvr1::Atomic(sequence).load(std::memory_order_relaxed)|1u;
        pvr1::Atomic(sequence).store(odd);
        for(size_t i=0;i<words.size();++i)
            pvr1::Atomic(words[i]).store(copy[i],std::memory_order_release);
        pvr1::Atomic(sequence).store(odd+1,std::memory_order_release);
    }
    Gaze load(uint32_t now) noexcept {
        for(int attempt=0;attempt<3;++attempt){
            const auto before=pvr1::Atomic(sequence).load(std::memory_order_acquire);
            if(before&1u)continue;
            Words copy;
            for(size_t i=0;i<words.size();++i)
                copy[i]=pvr1::Atomic(words[i]).load(std::memory_order_acquire);
            if(before!=pvr1::Atomic(sequence).load(std::memory_order_acquire))continue;
            const auto ray=std::bit_cast<Gaze>(copy);
            const auto& d=ray.direction;
            if(!ray.ns || ray.ns>INT64_MAX || now-ray.tick>90u ||
               !std::isfinite(d[0]) || !std::isfinite(d[1]) || !(d[2]<-.1f) || !std::isfinite(d[2]))return {};
            return ray;
        }
        return {};
    }
};
struct Queue {
    uint32_t signature, owner;
    pvr1::VideoConfig video; // Immutable startup configuration.
    uint32_t activeRender; // Atomic VID4 recommendation for the next OpenXR instance.
    float rotation[2][4];
    uint32_t locked;
    uint32_t aborted;
    uint64_t fence; // Direct D3D11 reads. Zero means synchronous fallback.
    Frame frames[8];
    GazeSlot gaze;
    CopyFrame copy;
};
static constexpr uint32_t signature=0x35515650; // PVQ5
static_assert(offsetof(Queue,copy)==1280 && sizeof(Queue)==1432);
static_assert(std::atomic_ref<uint32_t>::is_always_lock_free);

class Mapping {
    HANDLE file{};
public:
    Queue* data{};
    Mapping()=default;
    Mapping(const Mapping&)=delete;
    Mapping& operator=(const Mapping&)=delete;
    ~Mapping(){ close(); }
    void close(){
        if(data) UnmapViewOfFile(data);
        if(file) CloseHandle(file);
        data=nullptr;
        file=nullptr;
    }
    bool connect(DWORD pid, bool create){
        close();
        wchar_t name[80];
        swprintf_s(name,L"Local\\PSVRP_Pro_Quad5_%lu",pid);
        if (create) {
            file=CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,sizeof(Queue),name);
            if(file && GetLastError()==ERROR_ALREADY_EXISTS){ close(); return false; }
        } else file=OpenFileMappingW(FILE_MAP_READ|FILE_MAP_WRITE,FALSE,name);
        if(!file) return false;
        data=static_cast<Queue*>(MapViewOfFile(file,FILE_MAP_READ|FILE_MAP_WRITE,0,0,sizeof(Queue)));
        if(!data){close();return false;}
        return true;
    }
};
// Present skips a frame on contention. A reclaim must still honour already
// issued GPU reads even after an unrelated fault disabled new attachments.
class Access {
    Queue* q{};
public:
    explicit Access(Queue* data, bool wait=false,bool reclaim=false) {
        if(!data || (!reclaim && pvr1::Atomic(data->aborted).load()))return;
        auto start=GetTickCount64();
        do {
            uint32_t free=0;
            if(pvr1::Atomic(data->locked).compare_exchange_strong(free,1)){
                q=data;
                return;
            }
            if(!wait)return;
            SwitchToThread();
        }while(GetTickCount64()-start<50);
        pvr1::Atomic(data->aborted).store(1);
    }
    Access(const Access&)=delete;
    ~Access(){if(q)pvr1::Atomic(q->locked).store(0);}
    explicit operator bool()const{return q!=nullptr;}
};
inline bool has(const Frame& f,uint64_t h) {
    for(auto id:f.handle)if(id==h)return true;
    return false;
}
}
