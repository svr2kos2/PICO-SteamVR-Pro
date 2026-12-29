#pragma once
#include "session.h"

namespace psvrp::alignment {

// The compositor tracks the origin between polls. Only the orientation
// depends on the two observed poses, so polling latency cannot move the dot.
inline HmdMatrix34_t markerRotation(const Matrix& device,const Matrix& head) {
    auto x=head[0][3]-device[0][3],y=head[1][3]-device[1][3],z=head[2][3]-device[2][3];
    const auto length=std::hypot(x,y,z);
    if (length<1e-6) return {{{1,0,0,0},{0,1,0,0},{0,0,1,0}}};
    x/=length; y/=length; z/=length;
    // Point +Z at the viewer. Near vertical, use +Z instead of +Y as up.
    double a=z,b=0,c=-x;
    if (std::abs(y)>=.95) { a=-y; b=x; c=0; }
    const auto width=std::hypot(a,b,c);
    a/=width; b/=width; c/=width;
    const Matrix facing{{{a,y*c-z*b,x,0},{b,z*a-x*c,y,0},{c,x*b-y*a,z,0}}};
    const auto local=compose(inverse(device),facing);
    HmdMatrix34_t relative{};
    for (int i=0;i<3;++i) for (int j=0;j<3;++j)
        relative.m[i][j]=static_cast<float>(local[i][j]);
    return relative;
}

template<class Api>
class ManualMarker {
    Api* api;
    VROverlayHandle_t handle=k_ulOverlayHandleInvalid;
    std::string selected;
    void close() {
        if (!handle) return;
        api->HideOverlay(handle);
        api->DestroyOverlay(handle);
        handle=k_ulOverlayHandleInvalid;
    }
    bool create() {
        VROverlayHandle_t created{};
        if (!api || api->CreateOverlay("psvrp.pro.manual","PSVRP calibration",&created) || !created) return false;
        handle=created;
        // RGBA with a dark outline remains legible over bright passthrough.
        constexpr uint32_t size=96;
        static auto pixels=[] {
            std::array<std::array<unsigned char,4>,size*size> rgba{};
            for (uint32_t i=0;i<size*size;++i) {
                const auto x=std::abs(i%size-47.5),y=std::abs(i/size-47.5);
                const auto ring=std::abs(std::hypot(x,y)-38.);
                const auto cross=std::max(std::min(x,y),std::max(x,y)-13.);
                if (ring<4 || cross<3) rgba[i]={8,20,27,235};
                if (ring<2 || cross<1) rgba[i]={78,255,218,255};
            }
            return rgba;
        }();
        api->SetOverlayFlag(handle,VROverlayFlags_NoBackside,true);
        return !api->SetOverlayInputMethod(handle,VROverlayInputMethod_None) &&
               !api->SetOverlayFlag(handle,VROverlayFlags_VisibleInDashboard,true) &&
               !api->SetOverlayWidthInMeters(handle,.06f) &&
               !api->SetOverlayRaw(handle,pixels.data(),size,size,4);
    }
public:
    explicit ManualMarker(Api* overlays):api(overlays) {}
    ~ManualMarker() { close(); }
    ManualMarker(const ManualMarker&)=delete;
    ManualMarker& operator=(const ManualMarker&)=delete;

    // Hot updates keep the selection. Pass the manual command intact so
    // the session can verify the physical source before exposing readback.
    void route(const std::string& command) {
        if (command.starts_with("apply ")) return;
        std::string next;
        if (command=="manual" || command.starts_with("manual ")) {
            if (command.size()>7) next=command.substr(7);
        }
        if (selected!=next) close();
        selected=std::move(next);
    }
    bool update(const Reply& reply) {
        if (!selected.empty() && reply.error.empty() && reply.applied && reply.effective && reply.head) {
            for (const auto& target:reply.targets) {
                if (target.serial!=selected || !target.pose) continue;
                if (target.fused && !target.display) break;
                // Readback includes a possible external correction downstream
                // of the proxy. Keep the current billboard during a lost read.
                if (!target.display && handle) return api->IsOverlayVisible(handle);
                const auto device=target.display.value_or(compose(*reply.effective,*target.pose));
                const auto pose=markerRotation(device,*reply.head);
                if ((!handle && !create()) ||
                    api->SetOverlayTransformTrackedDeviceRelative(handle,target.slot,&pose) ||
                    api->ShowOverlay(handle)) break;
                return api->IsOverlayVisible(handle);
            }
        }
        close();
        return false;
    }
};
} // namespace psvrp::alignment
