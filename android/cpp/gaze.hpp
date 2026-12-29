#pragma once
#include "common.hpp"

// B3110 / Pico XRRuntime 2.2.0 reports literal 2 even hours after boot.
// Keep the real timestamp (including old samples) in every other case.
constexpr XrTime gazeMeasurementTime(bool pico,XrTime reported,XrTime now) {
    return pico && reported==2 && now>1000000000LL ? 0 : reported;
}
static_assert(gazeMeasurementTime(true,2,81000000000000LL)==0);
static_assert(gazeMeasurementTime(false,2,81000000000000LL)==2);
static_assert(gazeMeasurementTime(true,7500000000LL,8000000000LL)==7500000000LL);

// Optional XR_EXT_eye_gaze_interaction input. This path is set up only after
// both the negotiated layout and the Android permission gate allow sampling.
class Gaze {
    XrActionSet actions{};
    XrAction pose{};
    XrSpace space{};
    bool worldTime=true,viewTime=true;
    bool picoRuntime=false,reportedPlaceholder=false;

    void bind(XrInstance xr,XrSystemId system) {
        XrInstanceProperties runtime{XR_TYPE_INSTANCE_PROPERTIES};
        picoRuntime=xrGetInstanceProperties(xr,&runtime)==XR_SUCCESS &&
                    std::strncmp(runtime.runtimeName,"Pico XRRuntime",14)==0;
        XrSystemEyeGazeInteractionPropertiesEXT eye{XR_TYPE_SYSTEM_EYE_GAZE_INTERACTION_PROPERTIES_EXT};
        XrSystemProperties properties{XR_TYPE_SYSTEM_PROPERTIES,&eye};
        CHECK(xrGetSystemProperties(xr,system,&properties));
        require(eye.supportsEyeGazeInteraction,"No eye gaze support");
        XrActionSetCreateInfo set{XR_TYPE_ACTION_SET_CREATE_INFO};
        strcpy(set.actionSetName,"stream");
        strcpy(set.localizedActionSetName,"PSVRP");
        CHECK(xrCreateActionSet(xr,&set,&actions));
        XrActionCreateInfo input{XR_TYPE_ACTION_CREATE_INFO};
        input.actionType=XR_ACTION_TYPE_POSE_INPUT;
        strcpy(input.actionName,"gaze");
        strcpy(input.localizedActionName,"Gaze");
        CHECK(xrCreateAction(actions,&input,&pose));
        XrActionSuggestedBinding binding{pose};
        CHECK(xrStringToPath(xr,"/user/eyes_ext/input/gaze_ext/pose",&binding.binding));
        XrInteractionProfileSuggestedBinding profile{XR_TYPE_INTERACTION_PROFILE_SUGGESTED_BINDING};
        CHECK(xrStringToPath(xr,"/interaction_profiles/ext/eye_gaze_interaction",&profile.interactionProfile));
        profile.countSuggestedBindings=1;
        profile.suggestedBindings=&binding;
        CHECK(xrSuggestInteractionProfileBindings(xr,&profile));
    }

public:
    void close() {
        if (space) xrDestroySpace(space);
        if (actions) xrDestroyActionSet(actions);
        space=XR_NULL_HANDLE;
        actions=XR_NULL_HANDLE;
        pose=XR_NULL_HANDLE;
    }

    void init(XrInstance xr,XrSystemId system) {
        try {
            bind(xr,system);
        } catch (const std::exception& e) {
            close();
            WARN("XR gaze unavailable, using centered focus: %s",e.what());
        }
    }

    XrActionSet actionSet() const { return actions; }

    void createSpace(XrSession session) {
        XrActionSpaceCreateInfo info{XR_TYPE_ACTION_SPACE_CREATE_INFO};
        info.action=pose;
        info.poseInActionSpace=identity;
        if (XR_SUCCEEDED(xrCreateActionSpace(session,&info,&space))) INFO("XR gaze binding ready");
        else {
            WARN("XR gaze space unavailable, using centered focus");
            close();
        }
    }

    bool active() const { return space!=XR_NULL_HANDLE; }

    // A zero-length orientation denotes an invalid sample inside the process.
    // Kotlin maps this to the EYE1 timestamp-zero sentinel, never a head ray.
    struct Sample {
        XrQuaternionf direction{};
        XrTime measured{};
    };
    Sample sample(XrSession session,XrSpace base,XrTime display,XrTime now,bool view=false) {
        // A runtime rejecting the optional time chain relative to VIEW must
        // not change the timing of the world-space feed used by encoding.
        bool& requestTime=view?viewTime:worldTime;
        XrActionStateGetInfo input{XR_TYPE_ACTION_STATE_GET_INFO,nullptr,pose};
        XrActionStatePose state{XR_TYPE_ACTION_STATE_POSE};
        if (xrGetActionStatePose(session,&input,&state)!=XR_SUCCESS || !state.isActive) return {};
        // Prefer the display-time sample. Some runtimes only support the current time.
        for (XrTime when:{display,now}) {
            XrEyeGazeSampleTimeEXT time{XR_TYPE_EYE_GAZE_SAMPLE_TIME_EXT};
            XrSpaceLocation loc{XR_TYPE_SPACE_LOCATION,requestTime?&time:nullptr};
            XrResult result=xrLocateSpace(space,base,when,&loc);
            if (requestTime && XR_FAILED(result) && result!=XR_ERROR_TIME_INVALID) {
                // Some runtimes support gaze poses but reject the optional output chain.
                loc={XR_TYPE_SPACE_LOCATION};
                result=xrLocateSpace(space,base,when,&loc);
                if (result==XR_SUCCESS) requestTime=false;
            }
            if (result!=XR_SUCCESS || !(loc.locationFlags&XR_SPACE_LOCATION_ORIENTATION_VALID_BIT)) continue;
            const auto q=loc.pose.orientation;
            const float norm=q.x*q.x+q.y*q.y+q.z*q.z+q.w*q.w;
            if (!(norm>=.98f && norm<=1.02f)) continue;
            const float k=1.f/std::sqrt(norm);
            const auto measured=requestTime?gazeMeasurementTime(picoRuntime,time.time,now):0;
            if (!reportedPlaceholder && requestTime && time.time && !measured) {
                INFO("XR gaze timestamp placeholder, using observation time");
                reportedPlaceholder=true;
            }
            return {{k*q.x,k*q.y,k*q.z,k*q.w},measured};
        }
        return {};
    }
};
