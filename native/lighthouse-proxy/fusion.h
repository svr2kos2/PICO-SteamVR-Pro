#pragma once
#include "fused_controller.h"
#include "controllers/registry.h"

namespace psvrp::lighthouse {

// All unselected devices retain their original registration and property
// containers. Only the two properties owned by a persistent hand are masked.
class Fusion final : public IVRProperties {
    IVRProperties* props=nullptr;
    ControllerObservation observation;
    psvrp::controllers::Device selected[2]{};
    FusionInput controls;
    FusedController controllers[2];
    LaserFocus focus;
    std::optional<routes::Snapshot> layout;
    unsigned mask=0;
    bool contextOpen=false;
    bool observeUnmatchedOnly=false;
public:
    unsigned active() const { return mask; }
    unsigned buttonState() const { return controls.buttonState(); }
    void open(IVRDriverContext* context,IVRServerDriverHost* host,IVRDriverLog* log,alignment::Writer& raw,
              alignment::Receiver& correction,const wchar_t* routeMapping) {
        const auto session=psvrp::controllers::requested();
        const bool learn=observation.open();
        wchar_t filter[2]{};
        observeUnmatchedOnly=learn && GetEnvironmentVariableW(L"PSVRP_FUSION_UNMATCHED_ONLY",filter,2)==1 && filter[0]==L'1';
        if (!session.mask && !learn) return;
        props=static_cast<IVRProperties*>(context->GetGenericInterface(IVRProperties_Version));
        auto* input=static_cast<IVRDriverInput*>(context->GetGenericInterface(IVRDriverInput_Version));
        if (!props) { observation.close(); return; }
        controls.configure(input,learn?&observation:nullptr);
        if (!session.mask || !input) return;
        controls.onPress(this,[](void* ctx,int side) { static_cast<Fusion*>(ctx)->controllers[side].press(); });
        wchar_t enabled[2]{};
        if (GetEnvironmentVariableW(L"PSVRP_FUSION_ROUTES",enabled,2)==1 && enabled[0]==L'1') {
            // DeviceRoutes uses the OpenVR helpers in this DLL. Give it the
            // real context, independent of the installed driver's wrappers.
            contextOpen=InitServerDriverContext(context)==VRInitError_None;
            if (contextOpen) {
                routes::Reader reader;
                if (reader.open(routeMapping)) for (int i=0;i<8;++i) {
                    bool busy=false;
                    layout=reader.poll(busy);
                    if (!busy) break;
                    Sleep(1);
                }
                if (layout && !layout->validLayout()) layout.reset();
            } else CleanupDriverContext();
        }
        for (int side=0;side<2;++side) if (session.mask&(1u<<side)) {
            if (controllers[side].configure(side,session.devices[side],host,props,log,raw,correction,controls,
                                            contextOpen,layout?&*layout:nullptr)) {
                selected[side]=session.devices[side];
                mask|=1u<<side;
                if (log) log->Log(side?"PSVRP fusion right: registered":"PSVRP fusion left: registered");
            } else if (log) log->Log("PSVRP fusion: hand registration rejected, using ordinary inputs");
        }
    }
    void close() {
        observation.close();
        if (!props) return;
        for (auto& c:controllers) c.close();
        focus={};
        mask=0;
        layout.reset();
        // A native device can receive Deactivate after provider cleanup.
        // Keep forwarding its properties to the original interface.
        if (contextOpen) { CleanupDriverContext(); contextOpen=false; }
    }
    void accepted(const char* serial,ETrackedDeviceClass cls) {
        if (cls==TrackedDeviceClass_Controller && (!observeUnmatchedOnly || !find(serial,cls)))
            observation.added(serial);
    }
    void* interfaceFor(const char* version,void* original) {
        if ((!mask && !observation.enabled()) || !original || !version) return original;
        if (!strcmp(version,IVRDriverInput_Version)) return static_cast<IVRDriverInput*>(&controls);
        if (!strcmp(version,"IVRDriverInput_004")) return controls.legacy(original);
        if (!strcmp(version,IVRProperties_Version)) return static_cast<IVRProperties*>(this);
        return original;
    }
    FusedController* find(const char* serial,ETrackedDeviceClass cls) {
        if (mask && serial && cls==TrackedDeviceClass_Controller)
            for (int i=0;i<2;++i)
                if ((mask&(1u<<i)) && controllers[i].matches(serial)) return &controllers[i];
        return nullptr;
    }
    bool forward(uint32_t id,const DriverPose_t& pose,uint32_t size) {
        if (mask && size==sizeof(pose)) for (auto& hand:controllers) if (hand.owns(id)) {
            hand.physical(pose);
            return true;
        }
        return false;
    }
    unsigned pulse(const hands::Snapshot* frame,const routes::Snapshot* sample,uint64_t now,int visibility) {
        if (visibility==psvrp::fusion::query) return mask;
        unsigned sources=0;
        LaserSource state[2]{};
        if (!frame || !sample || sample->pose_id!=frame->pose_id || !layout || !sample->matches(*layout))
            sample=nullptr;
        for (int i=0;i<2;++i) if (mask&(1u<<i))
            sources|=controllers[i].pulse(frame,sample,now,visibility,state[i])<<(i*8);
        if (!contextOpen || !layout) return sources;
        const unsigned ordinary=(3u&~mask) |
            ((sources&255)==psvrp::fusion::Fallback?1u:0u) |
            ((sources>>8)==psvrp::fusion::Fallback?2u:0u);
        for (int i=0;i<2;++i) if (sample && (ordinary&(1u<<i))) state[i].optical(*frame,*sample,i);
        psvrp::fusion::LaserControl command[2]{};
        focus.update(state,now,visibility,command);
        for (int i=0;i<2;++i) {
            if (ordinary&(1u<<i)) sources|=command[i].pack(i);
            else if (!controllers[i].dashboard(frame,sample,now,command[i]) && command[i].capture)
                focus.rejected(i);
        }
        return sources;
    }
    bool allow(const VREvent_t& event) const { return !mask || controls.allowHaptic(event); }

    ETrackedPropertyError ReadPropertyBatch(PropertyContainerHandle_t c,PropertyRead_t* data,uint32_t n) override {
        return props->ReadPropertyBatch(c,data,n);
    }
    ETrackedPropertyError WritePropertyBatch(PropertyContainerHandle_t c,PropertyWrite_t* data,uint32_t n) override {
        observation.properties(c,data,n); // before masking the native model and input profile
        if (!data || (!controllers[0].ownsContainer(c) && !controllers[1].ownsContainer(c)))
            return props->WritePropertyBatch(c,data,n);
        auto managed=[](const PropertyWrite_t& value) {
            return value.prop==Prop_InputProfilePath_String || value.prop==Prop_RenderModelName_String;
        };
        if (std::none_of(data,data+n,managed)) return props->WritePropertyBatch(c,data,n);
        std::vector<PropertyWrite_t> writes;
        for (uint32_t i=0;i<n;++i) if (!managed(data[i])) writes.push_back(data[i]);
        const auto result=writes.empty()?TrackedProp_Success:
            props->WritePropertyBatch(c,writes.data(),static_cast<uint32_t>(writes.size()));
        for (uint32_t i=0,j=0;i<n;++i)
            data[i].eError=managed(data[i])?TrackedProp_Success:writes[j++].eError;
        return result;
    }
    const char* GetPropErrorNameFromEnum(ETrackedPropertyError err) override {
        return props->GetPropErrorNameFromEnum(err);
    }
    PropertyContainerHandle_t TrackedDeviceToPropertyContainer(TrackedDeviceIndex_t id) override {
        const auto c=props->TrackedDeviceToPropertyContainer(id);
        if (observation.enabled()) {
            const char* known=nullptr;
            for (int i=0;i<2;++i) if ((mask&(1u<<i)) && controllers[i].ownsContainer(c)) known=selected[i].serial;
            observation.container(c,props,known);
        }
        return c;
    }
};
} // namespace psvrp::lighthouse
