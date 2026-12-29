#pragma once
#include <openxr/openxr.h>
#include <algorithm>
#include <array>
#include <cmath>
#include <numbers>

// XFC2 flags 0..2 indicate independently valid sources. The writer adds the
// capture acknowledgement (bit 3) from the same XFS1 generation as the sample.
struct FaceSample {
    static_assert(XR_FACE_EXPRESSION_COUNT_BD==52 && XR_FACE_EXPRESSION_NOSE_SNEER_L_BD==19);
    static constexpr int denied=16, unavailable=32, paused=64;
    int epoch=0, flags=0;
    std::array<float,2+XR_FACE_EXPRESSION_COUNT_BD> values{}; // pitch, yaw, BD channels

    // The BD eye-look weights also carry direction. Keep eye authorization
    // independent even if this runtime fills them without EYE_TRACKING.
    void removeGaze() {
        flags&=~4;
        values[0]=values[1]=0.f;
        for (auto first:{XR_FACE_EXPRESSION_EYE_LOOK_DROP_L_BD,XR_FACE_EXPRESSION_EYE_LOOK_DROP_R_BD})
            std::fill_n(values.begin()+2+first,4,0.f);
    }

    // VIEW-relative OpenXR -Z ray. OSC uses positive down and right, in degrees.
    // Use the observation time on runtimes that omit a physical timestamp.
    void gaze(XrQuaternionf q,XrTime measured,XrTime now) {
        if (flags & (denied|unavailable|paused)) return;
        if (measured && (measured<now-50'000'000 || measured>now+50'000'000)) return;
        const float n=q.x*q.x+q.y*q.y+q.z*q.z+q.w*q.w;
        if (!(n>=.99f && n<=1.01f)) return;
        const float x=-2*(q.x*q.z+q.w*q.y);
        const float y= 2*(q.w*q.x-q.y*q.z);
        const float forward=n-2*(q.x*q.x+q.y*q.y);
        if (forward<=0) return;
        constexpr float degrees=180.f/std::numbers::pi_v<float>;
        values[0]=std::atan2(-y,std::hypot(x,forward))*degrees;
        values[1]=std::atan2(x,forward)*degrees;
        flags|=4;
    }
};

// Only the XR thread owns and calls the tracker. Losing focus or permission
// drops the handle. A failed creation is retried only after a state change.
class FaceTracker {
    PFN_xrCreateFaceTrackerBD create{};
    PFN_xrDestroyFaceTrackerBD destroy{};
    PFN_xrGetFacialSimulationDataBD read{};
    XrFaceTrackerBD tracker{};
    int epoch=0, failure=0;

    static int error(XrResult result) {
        return result==XR_ERROR_PERMISSION_INSUFFICIENT ? FaceSample::denied : FaceSample::unavailable;
    }
public:
    void bind(PFN_xrCreateFaceTrackerBD start,PFN_xrDestroyFaceTrackerBD end,PFN_xrGetFacialSimulationDataBD get) {
        create=start;
        destroy=end;
        read=get;
    }
    void stop() {
        if (tracker) destroy(tracker);
        tracker=XR_NULL_HANDLE;
        epoch=failure=0;
    }
    FaceSample sample(XrSession session,XrTime display,int request,int blocked) {
        FaceSample out{};
        out.epoch=request;
        if (request!=epoch || blocked) stop();
        if (!(request&1)) return out;
        if (blocked) {
            out.flags=blocked;
            return out;
        }
        if (request!=epoch) {
            epoch=request;
            // No audio-based lip tracking fallback.
            const XrFaceTrackerCreateInfoBD info{XR_TYPE_FACE_TRACKER_CREATE_INFO_BD,nullptr,
                                                 XR_FACIAL_SIMULATION_MODE_DEFAULT_BD};
            XrFaceTrackerBD handle{};
            const auto result=create ? create(session,&info,&handle) : XR_ERROR_FEATURE_UNSUPPORTED;
            if (result==XR_SUCCESS && handle) tracker=handle;
            else failure=error(result);
        }
        if (!tracker) {
            out.flags=failure;
            return out;
        }
        const XrFacialSimulationDataGetInfoBD info{XR_TYPE_FACIAL_SIMULATION_DATA_GET_INFO_BD,nullptr,display};
        XrFacialSimulationDataBD data{};
        data.type=XR_TYPE_FACIAL_SIMULATION_DATA_BD;
        data.faceExpressionWeightCount=XR_FACE_EXPRESSION_COUNT_BD;
        data.faceExpressionWeights=out.values.data()+2;
        const auto result=read(tracker,&info,&data);
        if (result!=XR_SUCCESS || data.faceExpressionWeightCount!=XR_FACE_EXPRESSION_COUNT_BD) {
            out.values.fill(0.f);
            out.flags=error(result);
            if (out.flags==FaceSample::denied) {
                stop();
                epoch=request;
                failure=out.flags;
            }
            return out;
        }
        out.flags=(data.isUpperFaceDataValid?1:0)|(data.isLowerFaceDataValid?2:0);
        for (int i=0;i<XR_FACE_EXPRESSION_COUNT_BD;i++) {
            float& w=out.values[i+2];
            const int area=i<XR_FACE_EXPRESSION_NOSE_SNEER_L_BD?1:2;
            w=(out.flags&area) && std::isfinite(w) ? std::clamp(w,0.f,1.f) : 0.f;
        }
        return out;
    }
};
