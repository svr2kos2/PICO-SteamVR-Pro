#pragma once
// Minimal OpenVR server shared by the HMD and fusion integration tests.
struct Host : IVRDriverContext, IVRServerDriverHost, IVRProperties, IVRDriverInput,
                    IVRDriverLog, IVRSettings, IVRDriverManager, IVRResources {
    ITrackedDeviceServerDriver *hmd{};
    DriverPose_t pose{};
    uint64_t adapter{};
    bool direct=false, transforms=false, xrSets=false;
    bool inputAvailable=true, gazeAdvertised=false, gazeCreated=false;
    bool proximityAdvertised=false, present=false;
    unsigned proximityReports{};
    bool headsetButtons[4]{};
    float turn[2]{};
    VREyeTrackingData_t gaze{};
    unsigned gazeReports{};
    unsigned renderReports{}, lastRender{};
    unsigned resolutionRefreshes{};
    float displayHz{};

    void *GetGenericInterface(const char *name, EVRInitError *err) override {
        if (err) *err=VRInitError_None;
        if (!strcmp(name,IVRServerDriverHost_Version)) return static_cast<IVRServerDriverHost*>(this);
        if (!strcmp(name,IVRProperties_Version)) return static_cast<IVRProperties*>(this);
        if (inputAvailable && !strcmp(name,IVRDriverInput_Version)) return static_cast<IVRDriverInput*>(this);
        if (!strcmp(name,IVRDriverLog_Version)) return static_cast<IVRDriverLog*>(this);
        if (!strcmp(name,IVRSettings_Version)) return static_cast<IVRSettings*>(this);
        if (!strcmp(name,IVRDriverManager_Version)) return static_cast<IVRDriverManager*>(this);
        if (!strcmp(name,IVRResources_Version)) return static_cast<IVRResources*>(this);
        if (err) *err=VRInitError_Init_InterfaceNotFound;
        return nullptr;
    }
    DriverHandle_t GetDriverHandle() override { return 1; }
    void Log(const char* line) override { std::puts(line); }
    bool TrackedDeviceAdded(const char *serial,ETrackedDeviceClass type,ITrackedDeviceServerDriver *dev) override {
        require(!hmd && !strcmp(serial,"PSVRP-PRO-HMD-1") && type==TrackedDeviceClass_HMD,"unexpected device");
        hmd=dev;
        return true;
    }
    void TrackedDevicePoseUpdated(uint32_t id,const DriverPose_t &p,uint32_t size) override {
        require(id==0 && size==sizeof(p),"pose ABI");
        pose=p;
    }
    void SetDisplayEyeToHead(uint32_t id,const HmdMatrix34_t& l,const HmdMatrix34_t& r) override {
        require(id==0 && l.m[0][3]==-.032f && r.m[0][3]==.032f,"eye transform");
        transforms=true;
    }
    ETrackedPropertyError WritePropertyBatch(PropertyContainerHandle_t handle,PropertyWrite_t *v,uint32_t n) override {
        for (uint32_t i=0;i<n;++i) {
            if (v[i].prop==Prop_DisplayFrequency_Float) {
                require(handle==20 && v[i].writeType==PropertyWrite_Set && v[i].unTag==k_unFloatPropertyTag &&
                        v[i].unBufferSize==sizeof(float),"display rate property");
                const float value=*static_cast<float*>(v[i].pvBuffer);
                if (n==2 && i==0) {
                    require(renderReports==resolutionRefreshes+1 && v[1].prop==v[0].prop &&
                            value==std::nextafter(displayHz,displayHz+1),
                            "settings refresh must follow resize in a single batch");
                    ++resolutionRefreshes;
                } else displayHz=value;
            }
            if (v[i].prop==Prop_GraphicsAdapterLuid_Uint64) {
                require(v[i].unBufferSize==sizeof(adapter),"LUID size");
                memcpy(&adapter,v[i].pvBuffer,sizeof(adapter));
            }
            if (v[i].prop==Prop_SupportsXrTextureSets_Bool)
                xrSets=*static_cast<bool*>(v[i].pvBuffer);
            if (v[i].prop==Prop_HasDriverDirectModeComponent_Bool)
                direct=*static_cast<bool*>(v[i].pvBuffer);
            if (v[i].prop==Prop_ContainsProximitySensor_Bool)
                proximityAdvertised=*static_cast<bool*>(v[i].pvBuffer);
            if (v[i].prop==Prop_SupportsXrEyeGazeInteraction_Bool) {
                require(handle==20 && v[i].unTag==k_unBoolPropertyTag &&
                        v[i].unBufferSize==sizeof(bool),"eye support property");
                gazeAdvertised=*static_cast<bool*>(v[i].pvBuffer);
            }
            v[i].eError=TrackedProp_Success;
        }
        return TrackedProp_Success;
    }
    ETrackedPropertyError ReadPropertyBatch(PropertyContainerHandle_t,PropertyRead_t*,uint32_t) override {
        return TrackedProp_UnknownProperty;
    }
    PropertyContainerHandle_t TrackedDeviceToPropertyContainer(TrackedDeviceIndex_t i) override { return 20+i; }
    const char *GetPropErrorNameFromEnum(ETrackedPropertyError) override { return "mock"; }
    EVRInputError CreateEyeTrackingComponent(uint64_t owner,const char* path,uint64_t* handle) override {
        require(!gazeCreated && owner==20 && path && !strcmp(path,"/eyetracking") && handle,
                "unexpected eye tracking component");
        gazeCreated=true;
        *handle=42;
        return VRInputError_None;
    }
    EVRInputError UpdateEyeTrackingComponent(uint64_t handle,const VREyeTrackingData_t* sample,double offset) override {
        require(gazeCreated && handle==42 && sample && std::isfinite(offset),"eye update ABI");
        require(!sample->bEyeOpennessValid,"unknown eye openness reported as valid");
        gaze=*sample;
        ++gazeReports;
        return VRInputError_None;
    }
    EVRInputError CreateBooleanComponent(uint64_t owner,const char* path,uint64_t* handle) override {
        const char* keys[]={"/input/psvrp_ai/click","/input/psvrp_crown/click",
                            "/input/psvrp_volume_up/click","/input/psvrp_volume_down/click"};
        for (unsigned i=0;i<4;++i) if (owner==20 && !strcmp(path,keys[i])) {
            *handle=1000+i;
            return VRInputError_None;
        }
        require(owner==20 && path && !strcmp(path,"/proximity") && handle,"unexpected HMD button");
        *handle=43;
        return VRInputError_None;
    }
    EVRInputError UpdateBooleanComponent(uint64_t handle,bool value,double offset) override {
        if (handle>=1000 && handle<1004) {
            headsetButtons[handle-1000]=value;
            return VRInputError_None;
        }
        require(proximityAdvertised && handle==43 && offset==0.,"proximity update ABI");
        present=value;
        ++proximityReports;
        return VRInputError_None;
    }
    EVRInputError CreateScalarComponent(uint64_t owner,const char* path,uint64_t* h,EVRScalarType,EVRScalarUnits) override {
        if (owner!=20) return VRInputError_InvalidParam;
        if (!strcmp(path,"/input/psvrp_turn/x")) *h=1004;
        else if (!strcmp(path,"/input/psvrp_turn/y")) *h=1005;
        else return VRInputError_InvalidParam;
        return VRInputError_None;
    }
    EVRInputError UpdateScalarComponent(uint64_t h,float v,double) override {
        if (h<1004 || h>1005) return VRInputError_InvalidParam;
        turn[h-1004]=v;
        return VRInputError_None;
    }
    EVRInputError CreateHapticComponent(uint64_t,const char*,uint64_t*) override { return VRInputError_InvalidParam; }
    EVRInputError CreateSkeletonComponent(uint64_t,const char*,const char*,const char*,EVRSkeletalTrackingLevel,
            const VRBoneTransform_t*,uint32_t,uint64_t*) override { return VRInputError_InvalidParam; }
    EVRInputError UpdateSkeletonComponent(uint64_t,EVRSkeletalMotionRange,const VRBoneTransform_t*,uint32_t) override { return VRInputError_InvalidParam; }
    EVRInputError CreatePoseComponent(uint64_t,const char*,uint64_t*) override { return VRInputError_InvalidParam; }
    EVRInputError UpdatePoseComponent(uint64_t,const HmdMatrix34_t*,double) override { return VRInputError_InvalidParam; }
    void VsyncEvent(double) override {}
    unsigned quitRequests{};
    void VendorSpecificEvent(uint32_t id,EVREventType type,const VREvent_Data_t&,double) override {
        require(id==k_unTrackedDeviceIndex_Hmd && type==VREvent_DriverRequestedQuit,"shutdown event");
        ++quitRequests;
    }
    bool IsExiting() override { return false; }
    bool PollNextEvent(VREvent_t*,uint32_t) override { return false; }
    void GetRawTrackedDevicePoses(float,TrackedDevicePose_t*,uint32_t) override {}
    void RequestRestart(const char*,const char*,const char*,const char*) override { std::abort(); }
    uint32_t GetFrameTimings(Compositor_FrameTiming*,uint32_t) override { return 0; }
    void SetDisplayProjectionRaw(uint32_t,const HmdRect2_t&,const HmdRect2_t&) override {}
    void SetRecommendedRenderTargetSize(uint32_t id,uint32_t w,uint32_t h) override {
        require(id==0 && w==h && aadt_profile::profile(w).valid(),"render target notification");
        lastRender=w;
        ++renderReports;
    }
    uint32_t LoadSharedResource(const char*,char*,uint32_t) override { return 0; }
    uint32_t GetResourceFullPath(const char*,const char*,char*,uint32_t) override { return 0; }
    uint32_t GetDriverCount() const override { return 1; }
    uint32_t GetDriverName(DriverId_t,char*,uint32_t) override { return 0; }
    DriverHandle_t GetDriverHandle(const char*) override { return 1; }
    bool IsEnabled(DriverId_t) const override { return true; }
    const char *GetSettingsErrorNameFromEnum(EVRSettingsError) override { return "mock"; }
    bool GetBool(const char*,const char*,EVRSettingsError*) override { return false; }
    int32_t GetInt32(const char*,const char*,EVRSettingsError*) override { return 0; }
    float GetFloat(const char*,const char*,EVRSettingsError*) override { return 0; }
    void GetString(const char*,const char*,char*,uint32_t,EVRSettingsError*) override {}
    void SetBool(const char*,const char*,bool,EVRSettingsError*) override { std::abort(); }
    void SetInt32(const char*,const char*,int32_t,EVRSettingsError*) override { std::abort(); }
    void SetFloat(const char*,const char*,float,EVRSettingsError*) override { std::abort(); }
    void SetString(const char*,const char*,const char*,EVRSettingsError*) override { std::abort(); }
    void RemoveSection(const char*,EVRSettingsError*) override { std::abort(); }
    void RemoveKeyInSection(const char*,const char*,EVRSettingsError*) override { std::abort(); }
};
