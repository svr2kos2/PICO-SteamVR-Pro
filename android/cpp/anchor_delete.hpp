#pragma once
#include <openxr/openxr.h>
#include <algorithm>
#include <cstring>
#include <vector>

// The BD unpersist API accepts a runtime handle, not a UUID. Check both the
// installation's own key list and the handle's UUID before issuing the call.
struct AnchorDelete {
    XrUuidEXT target{};
    bool queried=false;

    bool matches(const XrUuidEXT& other) const {
        return std::memcmp(target.data,other.data,16)==0;
    }
    bool known(const std::vector<XrUuidEXT>& keys) const {
        return !matches({}) && std::any_of(keys.begin(),keys.end(),[&](const auto& id){return matches(id);});
    }
    bool start(XrSenseDataProviderBD provider,XrAnchorBD anchor,XrFutureEXT& future,
               PFN_xrGetAnchorUuidBD getUuid,PFN_xrUnpersistSpatialAnchorAsyncBD unpersist) const {
        XrUuidEXT actual{};
        if (!anchor || getUuid(anchor,&actual)!=XR_SUCCESS || !matches(actual)) return false;
        const XrSpatialAnchorUnpersistInfoBD info{XR_TYPE_SPATIAL_ANCHOR_UNPERSIST_INFO_BD,nullptr,
            XR_PERSISTENCE_LOCATION_LOCAL_BD,anchor};
        return unpersist(provider,&info,&future)==XR_SUCCESS && future!=XR_NULL_FUTURE_EXT;
    }
    bool finish(XrSenseDataProviderBD provider,XrFutureEXT token,
                PFN_xrUnpersistSpatialAnchorCompleteBD complete) const {
        XrFutureCompletionEXT result{};
        result.type=XR_TYPE_FUTURE_COMPLETION_EXT;
        result.futureResult=XR_ERROR_RUNTIME_FAILURE;
        return complete(provider,token,&result)==XR_SUCCESS && result.futureResult==XR_SUCCESS;
    }
};
