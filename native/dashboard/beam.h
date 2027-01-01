#pragma once
#include "../include/beam.h"
#include <DirectXMath.h>
#include <bit>
#include <string_view>

namespace dashboard {
// The compositor still owns intersections, the cursor and all actions.
// Only draw a non-interactive strip, attached to the tracked controller
// so SteamVR applies the same late pose as it does to the render model.
inline bool beamTransform(const vr::HmdMatrix34_t& tip,const vr::HmdMatrix34_t& device,
                          const vr::HmdMatrix34_t& head,const vr::HmdMatrix34_t* cursor,
                          vr::HmdMatrix34_t& out,float& length) {
    using namespace DirectX;
    const auto load=[](const vr::HmdMatrix34_t& pose) {
        auto value=std::bit_cast<XMFLOAT3X4>(pose);
        return XMLoadFloat3x4(&value);
    };
    const auto local=load(tip), world=load(device);
    const auto start=local.r[3], forward=-local.r[2];
    if (!(std::abs(XMVectorGetX(XMVector3LengthSq(forward))-1.f)<.01f)) return false;
    const auto inverse=XMMatrixInverse(nullptr,world);
    const auto view=XMVector3TransformCoord(load(head).r[3],inverse)-start;
    auto across=XMVector3Cross(forward,view);
    if (XMVectorGetX(XMVector3LengthSq(across))<1e-8f) across=local.r[0];
    across=XMVector3Normalize(across);
    length=.75f;
    if (cursor) {
        const auto delta=XMVector3TransformCoord(load(*cursor).r[3],inverse)-start;
        const float along=XMVectorGetX(XMVector3Dot(delta,forward));
        if (along>.02f && along<6.f && XMVectorGetX(XMVector3Length(delta-along*forward))<.06f)
            length=along-.008f;
    }
    XMFLOAT3X4 matrix;
    XMStoreFloat3x4(&matrix,XMMATRIX(across,forward,XMVector3Cross(across,forward),start+forward*(length*.5f)));
    out=std::bit_cast<vr::HmdMatrix34_t>(matrix);
    return true;
}

class ControllerBeam {
    vr::IVROverlay& api;
    vr::IVRSystem& system;
    vr::VROverlayHandle_t handle{},cursor{};
    bool shown=false;
    float widthMeters=0;
    ULONGLONG next{};
    bool create() {
        if (api.CreateOverlay("psvrp.controller.beam","PSVRP Controller Beam",&handle)) return false;
        Buffer pixels(8*1024*4);
        for (size_t i=0;i<pixels.size()/4;++i) {
            const float x=(float(i%8)-3.5f)/2.f;
            pixels[i*4]=114; pixels[i*4+1]=203; pixels[i*4+2]=255;
            pixels[i*4+3]=BYTE(230*std::exp(-x*x)*std::min(1.f,float(i/8)/96));
        }
        if (api.SetOverlayInputMethod(handle,vr::VROverlayInputMethod_None) ||
            api.SetOverlayFlag(handle,vr::VROverlayFlags_VisibleInDashboard,true) ||
            api.SetOverlayWidthInMeters(handle,widthMeters) ||
            api.SetOverlayRaw(handle,pixels.data(),8,1024,4)) {
            api.DestroyOverlay(handle);
            handle=0;
            return false;
        }
        return true;
    }
    bool update() {
        const auto id=api.GetPrimaryDashboardDevice();
        if (!id || id>=vr::k_unMaxTrackedDeviceCount ||
            system.GetTrackedDeviceClass(id)!=vr::TrackedDeviceClass_Controller) return false;
        vr::ETrackedPropertyError error{};
        auto tip=system.GetMatrix34TrackedDeviceProperty(id,psvrp::beam::tip,&error);
        if (error) {
            // A separate, non-fused controller still uses its stock tip.
            char model[256]{};
            system.GetStringTrackedDeviceProperty(id,vr::Prop_RenderModelName_String,model,sizeof model,&error);
            if (error || !model[0] || std::string_view(model).starts_with("{psvrp_pro}")) return false;
            vr::RenderModel_ComponentState_t state{};
            vr::VRControllerState_t controller{};
            vr::RenderModel_ControllerMode_State_t mode{};
            auto* models=vr::VRRenderModels();
            if (!models || !models->GetComponentState(model,"tip",&controller,&mode,&state)) return false;
            tip=state.mTrackingToComponentLocal;
        }
        if (!tip.m[0][2] && !tip.m[1][2] && !tip.m[2][2]) return false;
        vr::TrackedDevicePose_t poses[vr::k_unMaxTrackedDeviceCount]{};
        system.GetDeviceToAbsoluteTrackingPose(vr::TrackingUniverseStanding,0,poses,id+1);
        if (!poses[0].bPoseIsValid || !poses[id].bPoseIsValid) return false;
        if (!cursor) api.FindOverlay("system.pointer",&cursor);
        vr::HmdMatrix34_t point{},transform{};
        const bool hit=cursor && api.IsOverlayVisible(cursor) &&
            !api.GetTransformForOverlayCoordinates(cursor,vr::TrackingUniverseStanding,{{.5f,.5f}},&point);
        float length{};
        if (!beamTransform(tip,poses[id].mDeviceToAbsoluteTracking,poses[0].mDeviceToAbsoluteTracking,
                           hit?&point:nullptr,transform,length)) return false;
        if (!handle && !create()) return false;
        return !api.SetOverlayTexelAspect(handle,widthMeters*128.f/length) &&
               !api.SetOverlayTransformTrackedDeviceRelative(handle,id,&transform) &&
               (shown || !api.ShowOverlay(handle));
    }
public:
    ControllerBeam(vr::IVROverlay& a,vr::IVRSystem& s):api(a),system(s) {}
    ~ControllerBeam() { if (handle) api.DestroyOverlay(handle); }
    bool tick() {
        if (!api.IsDashboardVisible()) {
            if (shown) api.HideOverlay(handle);
            shown=false;
            return false;
        }
        const auto now=GetTickCount64();
        if (now<next) return true;
        next=now+10;
        if (!widthMeters) {
            vr::ETrackedPropertyError err{};
            auto scale=system.GetFloatTrackedDeviceProperty(0,psvrp::beam::width,&err);
            if (err || !(scale>0)) { next=now+500; return false; }
            widthMeters=.005f*std::clamp(scale,.25f,4.f);
        }
        const bool visible=update();
        if (!visible && shown) api.HideOverlay(handle);
        shown=visible;
        return true;
    }
};
}
