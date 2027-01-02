#pragma once

#include <openvr_driver.h>
#include <DirectXMath.h>
#include "dashboard.hpp"
#include <cstdio>

namespace pvr {
using namespace vr;

struct InputComponent {
    VRInputComponentHandle_t handle{};
    float previous{};

    bool button(PropertyContainerHandle_t props,const char* path) {
        auto* in=VRDriverInput();
        return !in->CreateBooleanComponent(props,path,&handle) && handle &&
               !in->UpdateBooleanComponent(handle,false,0);
    }
    bool axis(PropertyContainerHandle_t props,const char* path,EVRScalarUnits units) {
        auto* in=VRDriverInput();
        return !in->CreateScalarComponent(props,path,&handle,VRScalarType_Absolute,units) &&
               handle && !in->UpdateScalarComponent(handle,0,0);
    }
    void set(bool value) {
        if (handle && previous!=float(value) && !VRDriverInput()->UpdateBooleanComponent(handle,value,0))
            previous=float(value);
    }
    void set(float value) {
        if (handle && previous!=value && !VRDriverInput()->UpdateScalarComponent(handle,value,0))
            previous=value;
    }
};

// PRT1 and PHN1 use PICO tracking space. SteamVR composes pose components
// onto /pose/raw, so supply inverse(device) * target from that same sample.
inline HmdMatrix34_t componentOffset(const float* target,const psvrp::hands::Joint* device) {
    using namespace DirectX;
    constexpr HmdMatrix34_t identity={{{1,0,0,0},{0,1,0,0},{0,0,1,0}}};
    if (!target || !device) return identity;
    const auto& d=*device;
    const auto base=XMVectorSet(d.qx,d.qy,d.qz,d.qw);
    const auto q=XMVectorSet(target[3],target[4],target[5],target[6]);
    const auto valid=[](FXMVECTOR rotation) {
        const float n=XMVectorGetX(XMQuaternionLengthSq(rotation));
        return n>.97f && n<1.03f;
    };
    if (!valid(base) || !valid(q) || !(std::abs(d.x)<=1000 && std::abs(d.y)<=1000 &&
        std::abs(d.z)<=1000 && std::abs(target[0])<=1000 && std::abs(target[1])<=1000 &&
        std::abs(target[2])<=1000)) return identity;
    const auto inverse=XMQuaternionConjugate(XMQuaternionNormalize(base));
    const auto delta=XMVectorSet(target[0]-d.x,target[1]-d.y,target[2]-d.z,0);
    // DirectXMath multiplies Q2 * Q1 and stores row vectors. StoreFloat3x4
    // transposes to SteamVR's convention, with translation in the last column.
    auto local=XMMatrixRotationQuaternion(XMQuaternionMultiply(XMQuaternionNormalize(q),inverse));
    local.r[3]=XMVectorSetW(XMVector3Rotate(delta,inverse),1);
    XMFLOAT3X4 matrix;
    XMStoreFloat3x4(&matrix,local);
    return std::bit_cast<HmdMatrix34_t>(matrix);
}

// One set of handles per registered device. Paths are frozen before the
// device is announced, exactly like the profile loaded by SteamVR.
class DeviceRoutes {
    struct Binding {
        uint32_t slot{};
        InputComponent first,second,touch,click,force;
        bool blocked=false;

        bool pose(const float* target,const psvrp::hands::Joint* device) {
            const auto m=componentOffset(target,device);
            return !VRDriverInput()->UpdatePoseComponent(first.handle,&m,0);
        }
        bool create(PropertyContainerHandle_t props,const psvrp::routes::Slot& source) {
            namespace r=psvrp::routes;
            char path[72];
            const auto component=[&](const char* field) {
                sprintf_s(path,"/input/%s/%s",source.path,field);
                return path;
            };
            switch (source.kind) {
            case r::Button: return first.button(props,component("click"));
            case r::Trigger: return first.axis(props,component("value"),VRScalarUnits_NormalizedOneSided);
            case r::Joystick:
            case r::Trackpad:
                return first.axis(props,component("x"),VRScalarUnits_NormalizedTwoSided) &&
                       second.axis(props,component("y"),VRScalarUnits_NormalizedTwoSided) &&
                       (source.kind==r::Joystick || touch.button(props,component("touch")));
            case r::PinchStick:
            case r::PinchTrigger:
                // App owns the two original raw click handles.
                if (strcmp(source.path,"psvrp_index_pinch") && strcmp(source.path,"psvrp_middle_pinch") &&
                    !click.button(props,component("click"))) return false;
                if (!touch.button(props,component("touch")) ||
                    !force.axis(props,component("force"),VRScalarUnits_NormalizedOneSided)) return false;
                if (source.kind==r::PinchTrigger)
                    return first.axis(props,component("value"),VRScalarUnits_NormalizedOneSided);
                return first.axis(props,component("x"),VRScalarUnits_NormalizedTwoSided) &&
                       second.axis(props,component("y"),VRScalarUnits_NormalizedTwoSided);
            case r::Pose:
                sprintf_s(path,"/pose/%s",source.path);
                return !VRDriverInput()->CreatePoseComponent(props,path,&first.handle) && first.handle && pose(nullptr,nullptr);
            default: return false;
            }
        }
        void publish(const psvrp::routes::Slot& source,const float* values,
                     const psvrp::hands::Joint* device,const psvrp::DashboardInput& input) {
            namespace r=psvrp::routes;
            switch (source.kind) {
            case r::Button:
                first.set(values && values[0]==1 && (!source.flags ||
                          (source.flags==r::Index ? input.click : input.locked)));
                break;
            case r::Trigger:
                first.set(values && values[0]>=0 && values[0]<=1 ? values[0] : 0.f);
                break;
            case r::Joystick:
            case r::Trackpad:
                if (values && !(std::abs(values[0])<=1 && std::abs(values[1])<=1)) values=nullptr;
                touch.set(values && values[2]==1);
                first.set(values ? values[0] : 0.f);
                second.set(values ? values[1] : 0.f);
                break;
            case r::PinchStick:
            case r::PinchTrigger:
                if (values && !(values[2]>=0 && values[2]<=1 &&
                    std::abs(values[3])<=1 && std::abs(values[4])<=1)) values=nullptr;
                click.set(values && values[0]==1);
                touch.set(values && values[1]==1);
                force.set(values ? values[2] : 0.f);
                if (source.kind==r::PinchTrigger) first.set(values ? values[2] : 0.f);
                else {
                    first.set(!blocked && values ? values[3] : 0.f);
                    second.set(!blocked && values ? values[4] : 0.f);
                }
                break;
            case r::Pose: pose(values,device); break;
            }
        }
    };
    const psvrp::routes::Snapshot* layout=nullptr;
    // Each hand has at most four unique pinch slots. Also publish a
    // hand-specific alias so a paired profile can give them different types.
    Binding bindings[psvrp::routes::capacity+4]{};
    uint32_t count=0;
    int stickSlot=-1;
    bool requireOpen=false;
public:
    struct Stick { float x=0,y=0; };
    void blockStickUntilOpen(bool blocked=true) { requireOpen=blocked; }
    void configure(const psvrp::routes::Snapshot* routes) { layout=routes; }
    void activate(PropertyContainerHandle_t props,psvrp::routes::Device device) {
        if (!layout) return;
        count=0;
        stickSlot=-1;
        requireOpen=false;
        for (uint32_t i=0;i<layout->count;++i) {
            const auto& source=layout->slots[i];
            if (source.device!=device) continue;
            if (source.kind==psvrp::routes::Joystick &&
                ((device==psvrp::routes::Left && !strcmp(source.path,"psvrp_left_move")) ||
                 (device==psvrp::routes::Right && !strcmp(source.path,"psvrp_move"))))
                stickSlot=int(i);
            if (source.kind==psvrp::routes::PinchStick || source.kind==psvrp::routes::PinchTrigger) {
                auto alias=source;
                sprintf_s(alias.path,"psvrp_%s_%s",device==psvrp::routes::Left?"left":"right",source.path+6);
                Binding separate{};
                separate.slot=i;
                if (separate.create(props,alias)) bindings[count++]=separate;
                else VRDriverLog()->Log("psvrp_pro: failed to register hand-specific pinch");
            }
            Binding binding{};
            binding.slot=i;
            if (binding.create(props,source)) bindings[count++]=binding;
            else {
                char line[128];
                sprintf_s(line,"psvrp_pro: failed to register route %s on device %u",source.path,source.device);
                VRDriverLog()->Log(line);
            }
        }
        char line[96];
        sprintf_s(line,"psvrp_pro: registered %u input routes on device %u",count,uint32_t(device));
        VRDriverLog()->Log(line);
    }
    // A scroll held over Dashboard close must not move the avatar. Both
    // hands can still drive game axes simultaneously without a gaze sample.
    Stick update(const psvrp::routes::Snapshot* sample,const psvrp::hands::Joint* device,
                const psvrp::DashboardInput& input={},bool managed=false,bool menu=false) {
        Stick stick;
        // A racing PHN1/PRT1 write yields no sample. Neutralize this pulse
        // without turning a transient read miss into a persistent lockout.
        if (stickSlot>=0 && sample) {
            if (!device) requireOpen=true;
            else {
                const auto& axis=sample->slots[stickSlot];
                if (axis.active!=1) requireOpen=false;
                else {
                    if (menu) requireOpen=true;
                    const auto* v=axis.values;
                    if ((menu?input.locked:!requireOpen) && std::abs(v[0])<=1 && std::abs(v[1])<=1)
                        stick={v[0],v[1]};
                }
            }
        }
        for (uint32_t i=0;i<count;++i) {
            auto& binding=bindings[i];
            const auto index=binding.slot;
            const auto* values=sample && sample->slots[index].active==1 ? sample->slots[index].values : nullptr;
            // On a hand transfer the accepted click can outlive the raw
            // pinch by a few frames. Only its designated Dashboard route
            // follows this state; ordinary user controls keep their values.
            if (managed && layout->slots[index].flags==psvrp::routes::Index) {
                binding.first.set(sample && input.click);
                continue;
            }
            if (int(index)==stickSlot) {
                binding.first.set(stick.x);
                binding.second.set(stick.y);
                continue;
            }
            if (layout->slots[index].kind==psvrp::routes::PinchStick && sample) {
                if (!device || menu) binding.blocked=true;
                else if (!values || values[0]!=1) binding.blocked=false;
            }
            binding.publish(layout->slots[index],values,device,input);
        }
        return stick;
    }
    void deactivate() {
        update(nullptr,nullptr);
        count=0;
    }
};
} // namespace pvr
