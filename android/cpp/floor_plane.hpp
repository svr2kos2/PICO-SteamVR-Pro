#pragma once
#include "common.hpp"
#include <algorithm>
#include <optional>

// Optional XR-thread collector. Only the caller decides whether a measured
// height is appropriate for the current floor. Never change the space here.
class FloorPlanes {
public:
    struct Plane { float y,width,height; };

private:
    XrInstance xr{};
    XrSystemId system{};
    XrSession session{};
    XrSenseDataProviderBD provider{};
    XrSenseDataSnapshotBD snapshot{};
    XrFutureEXT future{};
    bool enabled=false,started=false,loggedEmpty=false;
    XrTime next=0,deadline=0;
    PFN_xrPollFutureEXT poll{};
    PFN_xrCancelFutureEXT cancel{};
    PFN_xrDestroySenseDataSnapshotBD destroySnapshot{};
    PFN_xrStopSenseDataProviderBD stop{};
    PFN_xrDestroySenseDataProviderBD destroy{};

    void release() {
        if (future) {
            XrFutureCancelInfoEXT info{XR_TYPE_FUTURE_CANCEL_INFO_EXT,nullptr,future};
            cancel(xr,&info);
            future=XR_NULL_FUTURE_EXT;
        }
        if (snapshot) {
            destroySnapshot(snapshot);
            snapshot=XR_NULL_HANDLE;
        }
        if (provider) {
            if (started) stop(provider);
            destroy(provider);
            provider=XR_NULL_HANDLE;
        }
        started=false;
        next=deadline=0;
    }
    void start() {
        XrSystemSpatialPlanePropertiesBD planes{XR_TYPE_SYSTEM_SPATIAL_PLANE_PROPERTIES_BD};
        XrSystemProperties props{XR_TYPE_SYSTEM_PROPERTIES,&planes};
        CHECK(xrGetSystemProperties(xr,system,&props));
        require(planes.supportsSpatialPlane,"Spatial planes unavailable");

        // Resolve all cleanup entry points before creating any objects.
        poll=XR_PROC(xr,xrPollFutureEXT);
        cancel=XR_PROC(xr,xrCancelFutureEXT);
        destroySnapshot=XR_PROC(xr,xrDestroySenseDataSnapshotBD);
        stop=XR_PROC(xr,xrStopSenseDataProviderBD);
        destroy=XR_PROC(xr,xrDestroySenseDataProviderBD);
        XrSenseDataProviderCreateInfoBD ci{XR_TYPE_SENSE_DATA_PROVIDER_CREATE_INFO_BD,nullptr,
                                           XR_SENSE_DATA_PROVIDER_TYPE_PLANE_BD};
        CHECK(XR_PROC(xr,xrCreateSenseDataProviderBD)(session,&ci,&provider));
        XrSenseDataProviderStartInfoBD info{XR_TYPE_SENSE_DATA_PROVIDER_START_INFO_BD};
        CHECK(XR_PROC(xr,xrStartSenseDataProviderAsyncBD)(provider,&info,&future));
    }
    void query() {
        XrSenseDataProviderStateBD state{};
        CHECK(XR_PROC(xr,xrGetSenseDataProviderStateBD)(provider,&state));
        require(state==XR_SENSE_DATA_PROVIDER_STATE_RUNNING_BD,"Floor plane provider stopped");
        // PICO 6.4 rejects semantic filters on the plane provider. Query
        // upward planes, then require the actual FLOOR label on each result.
        auto up=XR_PLANE_ORIENTATION_HORIZONTAL_UPWARD_BD;
        XrSenseDataFilterPlaneOrientationBD filter{XR_TYPE_SENSE_DATA_FILTER_PLANE_ORIENTATION_BD,nullptr,1,&up};
        XrSenseDataQueryInfoBD info{XR_TYPE_SENSE_DATA_QUERY_INFO_BD,&filter};
        auto queryAsync=XR_PROC(xr,xrQuerySenseDataAsyncBD);
        auto status=queryAsync(provider,&info,&future);
        if (status==XR_ERROR_VALIDATION_FAILURE || status==XR_ERROR_FEATURE_UNSUPPORTED) {
            info.next=nullptr;
            status=queryAsync(provider,&info,&future);
        }
        CHECK(status);
    }
    std::vector<Plane> read(XrSpace world) {
        XrQueriedSenseDataGetInfoBD info{XR_TYPE_QUERIED_SENSE_DATA_GET_INFO_BD};
        XrQueriedSenseDataBD data{XR_TYPE_QUERIED_SENSE_DATA_BD};
        auto get=XR_PROC(xr,xrGetQueriedSenseDataBD);
        CHECK(get(snapshot,&info,&data));
        require(data.stateCountOutput<=32,"Invalid floor plane count");
        std::vector<XrSpatialEntityStateBD> items(data.stateCountOutput,{XR_TYPE_SPATIAL_ENTITY_STATE_BD});
        if (!items.empty()) {
            data.stateCapacityInput=items.size();
            data.states=items.data();
            CHECK(get(snapshot,&info,&data));
            require(data.stateCountOutput<=items.size(),"Invalid floor plane count");
            items.resize(data.stateCountOutput);
        }

        auto enumerate=XR_PROC(xr,xrEnumerateSpatialEntityComponentTypesBD);
        auto component=XR_PROC(xr,xrGetSpatialEntityComponentDataBD);
        std::vector<Plane> result;
        unsigned components=0;
        for (const auto& item:items) {
            std::array<XrSpatialEntityComponentTypeBD,16> types{};
            uint32_t count=0;
            if (XR_FAILED(enumerate(snapshot,item.entityId,types.size(),&count,types.data())) ||
                count>types.size()) continue;
            const auto end=types.begin()+count;
            auto has=[&](auto type){return std::find(types.begin(),end,type)!=end;};
            const unsigned mask=has(XR_SPATIAL_ENTITY_COMPONENT_TYPE_LOCATION_BD) |
                (has(XR_SPATIAL_ENTITY_COMPONENT_TYPE_SEMANTIC_BD)<<1) |
                (has(XR_SPATIAL_ENTITY_COMPONENT_TYPE_BOUNDING_BOX_2D_BD)<<2) |
                (has(XR_SPATIAL_ENTITY_COMPONENT_TYPE_PLANE_ORIENTATION_BD)<<3);
            components|=mask;
            if (mask!=0xf) continue;
            auto fetch=[&](XrSpatialEntityComponentTypeBD type,auto& out,const void* chain=nullptr) {
                XrSpatialEntityComponentGetInfoBD ci{XR_TYPE_SPATIAL_ENTITY_COMPONENT_GET_INFO_BD,
                                                      chain,item.entityId,type};
                return XR_SUCCEEDED(component(snapshot,&ci,
                    reinterpret_cast<XrSpatialEntityComponentDataBaseHeaderBD*>(&out)));
            };
            std::array<XrSemanticLabelBD,32> labels{};
            XrSpatialEntityComponentDataSemanticBD semantic{XR_TYPE_SPATIAL_ENTITY_COMPONENT_DATA_SEMANTIC_BD,
                                                            nullptr,labels.size(),0,labels.data()};
            if (!fetch(XR_SPATIAL_ENTITY_COMPONENT_TYPE_SEMANTIC_BD,semantic) ||
                semantic.labelCountOutput>labels.size()) continue;
            const auto last=labels.begin()+semantic.labelCountOutput;
            if (std::find(labels.begin(),last,XR_SEMANTIC_LABEL_FLOOR_BD)==last) continue;
            XrSpatialEntityComponentDataPlaneOrientationBD orientation{
                XR_TYPE_SPATIAL_ENTITY_COMPONENT_DATA_PLANE_ORIENTATION_BD,nullptr,XR_PLANE_ORIENTATION_MAX_ENUM_BD};
            if (!fetch(XR_SPATIAL_ENTITY_COMPONENT_TYPE_PLANE_ORIENTATION_BD,orientation) ||
                orientation.orientation!=XR_PLANE_ORIENTATION_HORIZONTAL_UPWARD_BD) continue;
            XrSpatialEntityComponentDataBoundingBox2DBD box{XR_TYPE_SPATIAL_ENTITY_COMPONENT_DATA_BOUNDING_BOX_2D_BD};
            if (!fetch(XR_SPATIAL_ENTITY_COMPONENT_TYPE_BOUNDING_BOX_2D_BD,box)) continue;
            const auto& rect=box.boundingBox2D;
            const auto& size=rect.extent;
            if (!std::isfinite(rect.offset.x) || !std::isfinite(rect.offset.y) ||
                !std::isfinite(size.width) || !std::isfinite(size.height) ||
                size.width<=0 || size.height<=0) continue;
            XrSpatialEntityLocationGetInfoBD base{XR_TYPE_SPATIAL_ENTITY_LOCATION_GET_INFO_BD,nullptr,world};
            XrSpatialEntityComponentDataLocationBD location{XR_TYPE_SPATIAL_ENTITY_COMPONENT_DATA_LOCATION_BD,
                                                            nullptr,{XR_TYPE_SPACE_LOCATION}};
            if (!fetch(XR_SPATIAL_ENTITY_COMPONENT_TYPE_LOCATION_BD,location,&base) ||
                !(location.location.locationFlags & XR_SPACE_LOCATION_POSITION_VALID_BIT)) continue;
            const float y=location.location.pose.position.y;
            if (std::isfinite(y)) result.push_back({y,size.width,size.height});
        }
        if (result.empty() && !loggedEmpty) {
            INFO("PICO floor planes empty entities=%zu components=0x%x (location=1 semantic=2 box2d=4 orientation=8)",
                 items.size(),components);
            loggedEmpty=true;
        }
        return result;
    }

public:
    FloorPlanes()=default;
    FloorPlanes(const FloorPlanes&)=delete;
    FloorPlanes& operator=(const FloorPlanes&)=delete;
    ~FloorPlanes() { close(); }

    bool configure(const std::vector<XrExtensionProperties>& available,std::vector<const char*>& extensions) {
        const char* names[]{XR_EXT_FUTURE_EXTENSION_NAME,XR_BD_SPATIAL_SENSING_EXTENSION_NAME,
                            XR_BD_SPATIAL_PLANE_EXTENSION_NAME};
        for (auto name:names)
            if (std::none_of(available.begin(),available.end(),[&](auto& ext){return !strcmp(name,ext.extensionName);}))
                return false;
        for (auto name:names)
            if (std::none_of(extensions.begin(),extensions.end(),[&](auto ext){return !strcmp(name,ext);}))
                extensions.push_back(name);
        return true;
    }
    void init(XrInstance instance,XrSystemId id,XrSession s,bool supported) {
        close();
        xr=instance;
        system=id;
        session=s;
        enabled=supported;
        loggedEmpty=false;
    }
    std::optional<std::vector<Plane>> tick(XrSpace world,XrTime t,bool allowed) {
        if (!enabled) return std::nullopt;
        if (!allowed) {
            if (provider) release();
            return std::nullopt;
        }
        if (!world || t<next) return std::nullopt;
        try {
            if (!future) {
                if (!provider) start();
                else query();
                require(future!=XR_NULL_FUTURE_EXT,"Missing floor plane future");
                deadline=t+12000000000LL;
                next=t+33000000LL;
                return std::nullopt;
            }
            XrFuturePollInfoEXT info{XR_TYPE_FUTURE_POLL_INFO_EXT,nullptr,future};
            XrFuturePollResultEXT out{XR_TYPE_FUTURE_POLL_RESULT_EXT};
            CHECK(poll(xr,&info,&out));
            if (out.state!=XR_FUTURE_STATE_READY_EXT) {
                require(t<deadline,"Floor plane query timed out");
                next=t+33000000LL;
                return std::nullopt;
            }
            if (!started) {
                XrFutureCompletionEXT done{XR_TYPE_FUTURE_COMPLETION_EXT};
                CHECK(XR_PROC(xr,xrStartSenseDataProviderCompleteBD)(session,future,&done));
                future=XR_NULL_FUTURE_EXT;
                CHECK(done.futureResult);
                started=true;
                return std::nullopt;
            }
            XrSenseDataQueryCompletionBD done{XR_TYPE_SENSE_DATA_QUERY_COMPLETION_BD};
            CHECK(XR_PROC(xr,xrQuerySenseDataCompleteBD)(provider,future,&done));
            future=XR_NULL_FUTURE_EXT;
            snapshot=done.snapshot;
            CHECK(done.futureResult);
            require(snapshot!=XR_NULL_HANDLE,"Missing floor plane snapshot");
            auto planes=read(world);
            destroySnapshot(snapshot);
            snapshot=XR_NULL_HANDLE;
            next=t+1000000000LL;
            return planes;
        } catch (const std::exception& error) {
            // A broken optional provider must never interrupt rendering.
            WARN("PICO floor planes unavailable: %s",error.what());
            close();
            return std::nullopt;
        }
    }
    void close() {
        release();
        enabled=false;
    }
};
