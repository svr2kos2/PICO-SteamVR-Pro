#pragma once
#include "common.hpp"
#include "anchor_tracking.hpp"
#include "anchor_delete.hpp"
#include <algorithm>

// Own all PICO anchor handles on the XR thread. Only use the live world
// passed into tick: selectFloor() replaces the original LOCAL space.
class SpatialAnchors {
    using State=AnchorTracking::State;
    using enum AnchorTracking::State;
    enum Result { Idle, Processing, Persisted, Failed, Deleted };
    enum Job { None, Start, Find, Create, Persist, FindDelete, Unpersist, SaveIndex, RemoveIndex };
    struct Candidate {
        XrUuidEXT uuid{};
        XrAnchorBD anchor{};
        XrSpace space{};
        AnchorTracking tracking{};
    };
    XrInstance xr{};
    XrSession session{};
    XrSenseDataProviderBD provider{};
    XrFutureEXT future{};
    Job job=None;
    Candidate temporary{};
    AnchorDelete removal{};
    std::vector<XrUuidEXT> keys;
    std::vector<Candidate> candidates;
    JNIEnv* env{};
    jobject activity{};
    jmethodID report{},ids{},saved{},removed{},keyResult{},allowed{},request{},activeEpoch{};
    jint epoch=0;
    AnchorReports reports;
    jint requestId=0;
    Result result=Idle;
    XrUuidEXT lastCreated{};
    bool enabled=false,started=false,preview=false;
    unsigned queries=0;
    XrTime deadline=0,queryAt=0,settle=0,permissionAt=0,createBy=0;

    static bool same(const XrUuidEXT& a,const XrUuidEXT& b) {
        return !memcmp(a.data,b.data,16);
    }
    void send(State state,XrTime t) {
        if (!reports.publish(state,t)) return;
        if (preview || !epoch) return; // No reports leave a preview or suspended session.
        // A complete snapshot, never a delta. Slot zero is independent of visibility.
        std::vector<XrUuidEXT> uuids{lastCreated};
        std::vector<float> poses;
        if (state==Tracked) {
            uuids.reserve(candidates.size()+1);
            poses.reserve(candidates.size()*7);
            for (const auto& c:candidates) {
                if (!c.tracking.visible) continue;
                uuids.push_back(c.uuid);
                const auto& p=c.tracking.reference.position;
                const auto& q=c.tracking.reference.orientation;
                poses.insert(poses.end(),{p.x,p.y,p.z,q.x,q.y,q.z,q.w});
            }
        }
        static_assert(sizeof(XrUuidEXT)==16);
        auto uid=env->NewByteArray(16*uuids.size());
        auto data=env->NewFloatArray(poses.size());
        require(uid && data,"Anchor report allocation");
        env->SetByteArrayRegion(uid,0,16*uuids.size(),reinterpret_cast<const jbyte*>(uuids.data()));
        if (!poses.empty()) env->SetFloatArrayRegion(data,0,poses.size(),poses.data());
        env->CallVoidMethod(activity,report,epoch,jint(state),jint(reports.generation),requestId,jint(result),uid,data);
        env->DeleteLocalRef(data);
        env->DeleteLocalRef(uid);
        require(!env->ExceptionCheck(),"Anchor report");
    }
    void loadKeys() {
        auto bytes=static_cast<jbyteArray>(env->CallObjectMethod(activity,ids));
        require(bytes && !env->ExceptionCheck(),"Anchor keys");
        int n=env->GetArrayLength(bytes);
        require(n%16==0 && n<=16384,"Invalid anchor keys");
        keys.resize(n/16);
        if (n) env->GetByteArrayRegion(bytes,0,n,reinterpret_cast<jbyte*>(keys.data()));
        env->DeleteLocalRef(bytes);
    }
    void bind(Candidate& c) {
        XrUuidEXT actual{};
        CHECK(XR_PROC(xr,xrGetAnchorUuidBD)(c.anchor,&actual));
        require(!same(actual,{}) && same(c.uuid,actual),"Anchor UUID mismatch");
        XrAnchorSpaceCreateInfoBD info{XR_TYPE_ANCHOR_SPACE_CREATE_INFO_BD,nullptr,c.anchor,identity};
        CHECK(XR_PROC(xr,xrCreateAnchorSpaceBD)(session,&info,&c.space));
    }
    void release(Candidate& c) {
        if (c.space) xrDestroySpace(c.space);
        if (c.anchor) XR_PROC(xr,xrDestroyAnchorBD)(c.anchor);
        c={};
    }
    void lookup(XrSenseDataSnapshotBD snap,bool forDelete) {
        XrQueriedSenseDataGetInfoBD info{XR_TYPE_QUERIED_SENSE_DATA_GET_INFO_BD};
        XrQueriedSenseDataBD data{XR_TYPE_QUERIED_SENSE_DATA_BD};
        auto get=XR_PROC(xr,xrGetQueriedSenseDataBD);
        CHECK(get(snap,&info,&data));
        require(data.stateCountOutput<=1024,"Invalid anchor count");
        std::vector<XrSpatialEntityStateBD> items(data.stateCountOutput,{XR_TYPE_SPATIAL_ENTITY_STATE_BD});
        if (!items.empty()) {
            data.stateCapacityInput=items.size();
            data.states=items.data();
            CHECK(get(snap,&info,&data));
            items.resize(data.stateCountOutput);
        }
        if (forDelete) {
            // An anchor in another room may have no locatable space. A fresh
            // handle from the filtered snapshot is enough to unpersist it.
            for (const auto& item:items) {
                if (!removal.matches(item.uuid)) continue;
                XrSpatialEntityAnchorCreateInfoBD ci{XR_TYPE_SPATIAL_ENTITY_ANCHOR_CREATE_INFO_BD,nullptr,snap,item.entityId};
                temporary.uuid=item.uuid;
                CHECK(XR_PROC(xr,xrCreateSpatialEntityAnchorBD)(provider,&ci,&temporary.anchor));
                return;
            }
            throw std::runtime_error("No PICO handle available for deletion");
        }
        ++queries;
        // Keep the handles of previous hits. A delayed or missing query result
        // is not proof of deletion. Only a current xrLocateSpace establishes visibility.
        for (const auto& item:items) {
            if (std::none_of(keys.begin(),keys.end(),[&](auto& id){return same(id,item.uuid);}) ||
                std::any_of(candidates.begin(),candidates.end(),[&](auto& c){return same(c.uuid,item.uuid);}))
                continue;
            XrSpatialEntityAnchorCreateInfoBD ci{XR_TYPE_SPATIAL_ENTITY_ANCHOR_CREATE_INFO_BD,nullptr,snap,item.entityId};
            Candidate c{item.uuid};
            if (XR_FAILED(XR_PROC(xr,xrCreateSpatialEntityAnchorBD)(provider,&ci,&c.anchor))) continue;
            try { bind(c); }
            catch (...) { release(c); continue; }
            candidates.push_back(c);
        }
    }
    void updateKey(jmethodID method,const XrUuidEXT& uuid) {
        auto uid=env->NewByteArray(16);
        require(uid,"Anchor UUID allocation");
        env->SetByteArrayRegion(uid,0,16,reinterpret_cast<const jbyte*>(uuid.data));
        env->CallVoidMethod(activity,method,uid);
        env->DeleteLocalRef(uid);
        require(!env->ExceptionCheck(),"Update anchor UUID");
    }
    void beginDelete() {
        job=Unpersist;
        require(removal.known(keys),"Unknown local anchor");
        require(env->CallBooleanMethod(activity,allowed),"Spatial permission unavailable");
        auto handle=temporary.anchor;
        for (const auto& c:candidates) {
            if (removal.matches(c.uuid)) handle=c.anchor;
        }
        if (!handle && !removal.queried) {
            job=FindDelete;
            removal.queried=true;
            XrSenseDataFilterUuidBD filter{XR_TYPE_SENSE_DATA_FILTER_UUID_BD,nullptr,1,&removal.target};
            XrSenseDataQueryInfoBD info{XR_TYPE_SENSE_DATA_QUERY_INFO_BD,&filter};
            CHECK(XR_PROC(xr,xrQuerySenseDataAsyncBD)(provider,&info,&future));
            return;
        }
        // Resolve completion before dispatch: an incomplete runtime should
        // never start a destructive operation that we cannot acknowledge.
        XR_PROC(xr,xrUnpersistSpatialAnchorCompleteBD);
        require(removal.start(provider,handle,future,XR_PROC(xr,xrGetAnchorUuidBD),
                XR_PROC(xr,xrUnpersistSpatialAnchorAsyncBD)),"PICO anchor deletion rejected");
    }
    void finishDelete() {
        std::erase_if(keys,[&](const auto& id){return removal.matches(id);});
        auto hit=std::find_if(candidates.begin(),candidates.end(),[&](const auto& c){return removal.matches(c.uuid);});
        if (hit!=candidates.end()) {
            const bool visible=hit->tracking.visible;
            release(*hit);
            candidates.erase(hit);
            // Deliberately removing the last visible UUID is not tracking loss.
            if (visible && std::none_of(candidates.begin(),candidates.end(),
                                        [](const auto& c){return c.tracking.visible;})) reports.last=Missing;
        }
        release(temporary);
        result=Deleted;
        reports.next=0;
        INFO("PICO spatial anchor unpersisted locally");
    }
    void cancelJob() {
        if (future) {
            XrFutureCancelInfoEXT cancel{XR_TYPE_FUTURE_CANCEL_INFO_EXT,nullptr,future};
            XR_PROC(xr,xrCancelFutureEXT)(xr,&cancel);
            future=XR_NULL_FUTURE_EXT;
        }
        job=None;
    }
    void complete() {
        XrFuturePollInfoEXT poll{XR_TYPE_FUTURE_POLL_INFO_EXT,nullptr,future};
        XrFuturePollResultEXT out{XR_TYPE_FUTURE_POLL_RESULT_EXT};
        CHECK(XR_PROC(xr,xrPollFutureEXT)(xr,&poll,&out));
        if (out.state!=XR_FUTURE_STATE_READY_EXT) return;
        const auto token=future;
        future=XR_NULL_FUTURE_EXT;
        // Leave job intact until success so an exception can be recovered per operation.
        const auto done=job;
        XrFutureCompletionEXT completion{XR_TYPE_FUTURE_COMPLETION_EXT};
        if (done==Start) {
            CHECK(XR_PROC(xr,xrStartSenseDataProviderCompleteBD)(session,token,&completion));
            CHECK(completion.futureResult);
            started=true;
        } else if (done==Find || done==FindDelete) {
            XrSenseDataQueryCompletionBD data{XR_TYPE_SENSE_DATA_QUERY_COMPLETION_BD};
            CHECK(XR_PROC(xr,xrQuerySenseDataCompleteBD)(provider,token,&data));
            CHECK(data.futureResult);
            auto destroy=XR_PROC(xr,xrDestroySenseDataSnapshotBD);
            try { lookup(data.snapshot,done==FindDelete); }
            catch (...) { destroy(data.snapshot); throw; }
            destroy(data.snapshot);
        } else if (done==Unpersist) {
            require(removal.finish(provider,token,XR_PROC(xr,xrUnpersistSpatialAnchorCompleteBD)),
                    "PICO anchor deletion failed");
            updateKey(removed,removal.target);
            job=RemoveIndex;
            return;
        } else if (done==Create) {
            XrSpatialAnchorCreateCompletionBD made{XR_TYPE_SPATIAL_ANCHOR_CREATE_COMPLETION_BD};
            CHECK(XR_PROC(xr,xrCreateSpatialAnchorCompleteBD)(provider,token,&made));
            CHECK(made.futureResult);
            temporary={made.uuid,made.anchor};
            require(!same(made.uuid,{}) &&
                    std::none_of(keys.begin(),keys.end(),[&](auto& id){ return same(id,made.uuid); }),
                    "Invalid created anchor UUID");
            require(env->CallBooleanMethod(activity,allowed),"Spatial permission unavailable");
            XrSpatialAnchorPersistInfoBD info{XR_TYPE_SPATIAL_ANCHOR_PERSIST_INFO_BD,nullptr,
                XR_PERSISTENCE_LOCATION_LOCAL_BD,temporary.anchor};
            CHECK(XR_PROC(xr,xrPersistSpatialAnchorAsyncBD)(provider,&info,&future));
            job=Persist;
            return;
        } else if (done==Persist) {
            CHECK(XR_PROC(xr,xrPersistSpatialAnchorCompleteBD)(provider,token,&completion));
            CHECK(completion.futureResult);
            updateKey(saved,temporary.uuid);
            job=SaveIndex;
            return;
        }
        job=None;
    }
    void finishCreate() {
        INFO("PICO spatial anchor persisted locally");
        keys.push_back(temporary.uuid);
        lastCreated=temporary.uuid;
        // Persistence is durable even if this runtime needs a fresh query
        // before a space can be created. Keep the UUID in both cases.
        try {
            bind(temporary);
            candidates.push_back(temporary);
            temporary={};
        } catch (const std::exception& ex) {
            WARN("PICO anchor localization deferred: %s",ex.what());
            release(temporary);
            queryAt=0;
        }
        result=Persisted;
        reports.next=0;
    }
    void advance(XrSpace world,XrSpace head,XrTime t) {
        if (job==SaveIndex || job==RemoveIndex) {
            // Settling storage is independent of rendering and XR futures.
            const jint committed=env->CallIntMethod(activity,keyResult);
            require(!env->ExceptionCheck() && committed>=0,"Anchor catalog commit failed");
            if (!committed) return;
            if (job==SaveIndex) finishCreate();
            else finishDelete();
            job=None;
            return;
        }
        if (future) {
            require(t<deadline,"Anchor operation timed out");
            complete();
            return;
        }
        deadline=t+12000000000LL;
        if (!provider) {
            job=Start;
            if (!preview) loadKeys();
            XrSenseDataProviderCreateInfoBD ci{XR_TYPE_SENSE_DATA_PROVIDER_CREATE_INFO_BD,nullptr,
                XR_SENSE_DATA_PROVIDER_TYPE_ANCHOR_BD};
            CHECK(XR_PROC(xr,xrCreateSenseDataProviderBD)(session,&ci,&provider));
            XrSenseDataProviderStartInfoBD info{XR_TYPE_SENSE_DATA_PROVIDER_START_INFO_BD};
            CHECK(XR_PROC(xr,xrStartSenseDataProviderAsyncBD)(provider,&info,&future));
        } else if (result==Processing && !removal.matches({})) {
            beginDelete();
        } else if (result==Processing && t>=settle) {
            job=Create;
            require(t<createBy,"Anchor creation timed out");
            XrPosef h{};
            if (!AnchorTracking::locate(head,world,t,h)) { job=None; return; }
            require(keys.size()<128,"Anchor limit reached");
            require(env->CallBooleanMethod(activity,allowed),"Spatial permission unavailable");
            // Fixed LOCAL axes, at head height and 45 cm along LOCAL -Z.
            auto pose=identity;
            pose.position=h.position;
            pose.position.z-=.45f;
            XrSpatialAnchorCreateInfoBD ci{XR_TYPE_SPATIAL_ANCHOR_CREATE_INFO_BD,nullptr,world,pose,t};
            CHECK(XR_PROC(xr,xrCreateSpatialAnchorAsyncBD)(provider,&ci,&future));
        } else if (t>=queryAt && candidates.size()<keys.size()) {
            job=Find;
            XrSenseDataFilterUuidBD filter{XR_TYPE_SENSE_DATA_FILTER_UUID_BD,nullptr,uint32_t(keys.size()),keys.data()};
            XrSenseDataQueryInfoBD info{XR_TYPE_SENSE_DATA_QUERY_INFO_BD,&filter};
            CHECK(XR_PROC(xr,xrQuerySenseDataAsyncBD)(provider,&info,&future));
            queryAt=t+(queries?3000000000LL:1000000000LL);
        }
    }
    State observe(XrSpace world,XrTime t) {
        if (!started || t<settle) return Pending;
        unsigned visible=0;
        bool warming=false;
        for (auto& c:candidates) {
            if (c.tracking.update(c.space,world,t)) reports.next=0;
            if (c.tracking.visible) ++visible;
            else if (c.tracking.validSince) warming=true;
        }
        const bool querying=candidates.size()<keys.size() && queries<2;
        return AnchorTracking::aggregate(visible,warming || querying,reports.last);
    }
    void takeRequest(XrTime t,bool focused) {
        if (result==Processing) return;
        auto packet=static_cast<jbyteArray>(env->CallObjectMethod(activity,request));
        require(!env->ExceptionCheck(),"Anchor request");
        if (!packet) return;
        const auto n=env->GetArrayLength(packet);
        require(n==4 || n==20,"Invalid anchor command");
        uint8_t bytes[20]{};
        env->GetByteArrayRegion(packet,0,n,reinterpret_cast<jbyte*>(bytes));
        env->DeleteLocalRef(packet);
        requestId=jint(uint32_t(bytes[0])<<24 | uint32_t(bytes[1])<<16 | uint32_t(bytes[2])<<8 | bytes[3]);
        lastCreated={};
        removal={};
        if (n==20) memcpy(removal.target.data,bytes+4,16);
        require(requestId && (n==4 || !removal.matches({})),"Invalid anchor request");
        result=enabled && focused?Processing:Failed;
        createBy=t+12000000000LL;
        reports.next=0;
    }
public:
    bool configure(JNIEnv* e,jobject a,const std::vector<XrExtensionProperties>& available,
                   std::vector<const char*>& extensions,const XrUuidEXT* target=nullptr) {
        env=e; activity=a;
        auto cls=env->GetObjectClass(a);
        preview=target!=nullptr;
        const int mode=preview ? 1 : env->CallIntMethod(activity,env->GetMethodID(cls,"anchorMode","()I"));
        if (preview) keys.push_back(*target);
        if (mode && !preview) {
            ids=env->GetMethodID(cls,"anchorIds","()[B");
            saved=env->GetMethodID(cls,"anchorSaved","([B)V");
            removed=env->GetMethodID(cls,"anchorRemoved","([B)V");
            keyResult=env->GetMethodID(cls,"anchorKeyResult","()I");
            request=env->GetMethodID(cls,"anchorRequest","()[B");
            activeEpoch=env->GetMethodID(cls,"anchorEpoch","()I");
            report=env->GetMethodID(cls,"anchorReport","(IIIII[B[F)V");
        }
        if (mode) allowed=env->GetMethodID(cls,"anchorAllowed","()Z");
        env->DeleteLocalRef(cls);
        require(!env->ExceptionCheck(),"Anchor methods");
        if (mode<=0) return false;
        const char* names[]{XR_EXT_FUTURE_EXTENSION_NAME,XR_BD_SPATIAL_SENSING_EXTENSION_NAME,
                            XR_BD_SPATIAL_ANCHOR_EXTENSION_NAME};
        for (auto name:names)
            if (std::none_of(available.begin(),available.end(),[&](auto& ext){return !strcmp(name,ext.extensionName);}))
                return false;
        for (auto name:names) extensions.push_back(name);
        return true;
    }
    void init(XrInstance instance,XrSession s,bool supported) {
        xr=instance; session=s; enabled=supported;
        if (report) INFO("PICO anchors enabled=%d",enabled);
    }
    void invalidate(const XrEventDataReferenceSpaceChangePending* change=nullptr) {
        if (!allowed || !reports.invalidate(change)) return;
        if (change) settle=std::max<XrTime>(settle,change->changeTime+300000000LL);
        for (auto& c:candidates) c.tracking={};
        queryAt=queries=0;
        send(enabled?Pending:Unavailable,0);
    }
    void tick(XrSpace world,XrSpace head,XrTime t,bool focused) {
        if (!allowed) return;
        try {
            if (!preview) {
                const jint current=env->CallIntMethod(activity,activeEpoch);
                require(!env->ExceptionCheck(),"Anchor sync status");
                if (epoch!=current) {
                    epoch=current;
                    reports.invalidate();
                    for (auto& c:candidates) c.tracking={};
                    queryAt=queries=0;
                }
                // No provider startup, new queries or localization while off.
                // Complete any already dispatched XR futures and disk commits.
                if (!epoch && job==None) return;
                if (epoch) takeRequest(t,focused);
            }
            if (!enabled) { send(Unavailable,t); return; }
            if (!focused) { send(Pending,t); return; }
            if (t>=permissionAt || !reports.next) {
                require(env->CallBooleanMethod(activity,allowed),"Spatial permission unavailable");
                permissionAt=t+100000000LL;
            }
            try {
                advance(world,head,t);
            } catch (const std::exception& ex) {
                if (env->ExceptionCheck()) env->ExceptionClear();
                if (job==Start || job==None) throw;
                WARN("PICO anchor operation failed: %s",ex.what());
                const auto failed=job;
                cancelJob();
                if (failed==Find) {
                    queryAt=t+3000000000LL;
                } else {
                    release(temporary);
                    result=Failed;
                    reports.next=0;
                }
            }
            if (preview || epoch) send(observe(world,t),t);
        } catch (const std::exception& ex) {
            if (env->ExceptionCheck()) env->ExceptionClear();
            WARN("PICO anchor unavailable: %s",ex.what());
            enabled=false;
            if (result==Processing) result=Failed;
            send(Unavailable,t);
        }
    }
    bool previewPose(XrPosef& pose) const {
        if (!preview || !enabled || reports.last!=Tracked || candidates.size()!=1 ||
            !candidates.front().tracking.visible) return false;
        pose=candidates.front().tracking.reference;
        return true;
    }
    bool available() const { return enabled; }
    void close() {
        try {
            cancelJob();
            for (auto& c:candidates) release(c);
            release(temporary);
            if (provider) {
                if (started) XR_PROC(xr,xrStopSenseDataProviderBD)(provider);
                XR_PROC(xr,xrDestroySenseDataProviderBD)(provider);
            }
        } catch (...) {}
    }
};
