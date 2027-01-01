#pragma once
#include "common.hpp"
#include "hand_sample.hpp"

// Joints do not depend on XR_EXT_hand_interaction or the eye action set.
class Hands {
    XrHandTrackerEXT tracker[2]{};
    PFN_xrLocateHandJointsEXT locate{};
    PFN_xrDestroyHandTrackerEXT destroy{};
    XrActionSet actions{};
    XrAction pinch[2]{};
    XrTime nextVisibleLog{};

    void bind(XrInstance xr) {
        XrActionSetCreateInfo set{XR_TYPE_ACTION_SET_CREATE_INFO};
        strcpy(set.actionSetName,"hands");
        strcpy(set.localizedActionSetName,"Hands");
        CHECK(xrCreateActionSet(xr,&set,&actions));
        XrActionSuggestedBinding bindings[2]{};
        for (int i=0;i<2;++i) {
            XrActionCreateInfo input{XR_TYPE_ACTION_CREATE_INFO};
            input.actionType=XR_ACTION_TYPE_FLOAT_INPUT;
            strcpy(input.actionName,i?"pinch_right":"pinch_left");
            strcpy(input.localizedActionName,i?"Right pinch":"Left pinch");
            CHECK(xrCreateAction(actions,&input,&pinch[i]));
            bindings[i].action=pinch[i];
            CHECK(xrStringToPath(xr,i?"/user/hand/right/input/pinch_ext/value":
                                     "/user/hand/left/input/pinch_ext/value",&bindings[i].binding));
        }
        XrInteractionProfileSuggestedBinding profile{XR_TYPE_INTERACTION_PROFILE_SUGGESTED_BINDING};
        CHECK(xrStringToPath(xr,"/interaction_profiles/ext/hand_interaction_ext",&profile.interactionProfile));
        profile.countSuggestedBindings=2;
        profile.suggestedBindings=bindings;
        CHECK(xrSuggestInteractionProfileBindings(xr,&profile));
    }

public:
    bool active() const { return tracker[0] || tracker[1]; }
    XrActionSet actionSet() const { return actions; }

    void dropActions() {
        if (actions) xrDestroyActionSet(actions);
        actions=XR_NULL_HANDLE;
    }

    void close() {
        dropActions();
        for (auto& hand:tracker) {
            if (hand) destroy(hand);
            hand=XR_NULL_HANDLE;
        }
    }

    void init(XrInstance xr,XrSystemId system,XrSession session,bool interaction) {
        try {
            XrSystemHandTrackingPropertiesEXT props{XR_TYPE_SYSTEM_HAND_TRACKING_PROPERTIES_EXT};
            XrSystemProperties properties{XR_TYPE_SYSTEM_PROPERTIES,&props};
            CHECK(xrGetSystemProperties(xr,system,&properties));
            require(props.supportsHandTracking,"No hand tracking support");
            auto create=XR_PROC(xr,xrCreateHandTrackerEXT);
            destroy=XR_PROC(xr,xrDestroyHandTrackerEXT);
            locate=XR_PROC(xr,xrLocateHandJointsEXT);
            for (int i=0;i<2;++i) {
                XrHandTrackerCreateInfoEXT info{XR_TYPE_HAND_TRACKER_CREATE_INFO_EXT};
                info.hand=i?XR_HAND_RIGHT_EXT:XR_HAND_LEFT_EXT;
                info.handJointSet=XR_HAND_JOINT_SET_DEFAULT_EXT;
                XrHandTrackerEXT hand{};
                const auto result=create(session,&info,&hand);
                if (result==XR_SUCCESS) tracker[i]=hand;
                else WARN("XR hand tracker side=%d failed result=%d",i,result);
            }
            if (active() && interaction) bind(xr);
        } catch (const std::exception& e) {
            dropActions();
            WARN("XR hand setup incomplete: %s",e.what());
        }
        INFO("XR hand trackers left=%d right=%d pinch=%d",!!tracker[0],!!tracker[1],!!actions);
    }

    HandSample sample(XrSession session,XrSpace world,XrTime now,bool focused,bool synced) {
        HandSample frame;
        if (focused) nextVisibleLog=0;
        const bool report=!focused && now>=nextVisibleLog;
        if (report) nextVisibleLog=now+2'000'000'000;
        XrHandJointsLocateInfoEXT info{XR_TYPE_HAND_JOINTS_LOCATE_INFO_EXT,nullptr,world,now};
        for (int i=0;i<2;++i) {
            if (!tracker[i]) continue;
            XrHandJointLocationEXT joints[XR_HAND_JOINT_COUNT_EXT]{};
            XrHandJointLocationsEXT out{XR_TYPE_HAND_JOINT_LOCATIONS_EXT,nullptr,XR_FALSE,XR_HAND_JOINT_COUNT_EXT,joints};
            const auto result=locate(tracker[i],&info,&out);
            if (report) INFO("XR visible hand=%d result=%d active=%d",i,int(result),int(out.isActive));
            if (result!=XR_SUCCESS || !out.isActive) continue;
            // NAN enables the fingertip-distance fallback. Keep the explicit
            // pinch channel neutral while the user operates system windows.
            float strength=focused?NAN:0.f;
            if (focused && actions && synced) {
                XrActionStateGetInfo input{XR_TYPE_ACTION_STATE_GET_INFO,nullptr,pinch[i]};
                XrActionStateFloat state{XR_TYPE_ACTION_STATE_FLOAT};
                if (xrGetActionStateFloat(session,&input,&state)==XR_SUCCESS && state.isActive)
                    strength=state.currentState;
            }
            frame.set(i,joints,strength);
        }
        return frame;
    }
};
