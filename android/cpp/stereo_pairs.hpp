#pragma once
#include <algorithm>
#include <array>
#include <cstdint>
#include <utility>
#include "pacing.hpp"

// Each eye has its own decoder and may independently lose pictures. Match
// actual surface timestamps, never acquisition order or nearest neighbours.
// Keep the buffer and its acquire fence together until both eyes are ready.
template<class Buffer>
class StereoPairs {
    struct Entry {
        int64_t pts{},arrived{};
        Buffer buffer{};
    };
    std::array<Entry,3> eyes[2]{};
    int64_t consumed{};
public:
    unsigned dropped[2]{};
    unsigned paired{};

    void push(unsigned eye,int64_t pts,Buffer buffer,int64_t arrived=0) {
        auto& queue=eyes[eye];
        auto it=std::min_element(queue.begin(),queue.end(),
            [](const Entry& a,const Entry& b){return a.pts<b.pts;});
        if (pts<=consumed || pts<=it->pts ||
            std::any_of(queue.begin(),queue.end(),[&](const Entry& entry){return entry.pts==pts;})) {
            ++dropped[eye];
            return;
        }
        if (it->pts) ++dropped[eye];
        *it={pts,arrived,std::move(buffer)};
    }

    bool pending() const {
        for (auto& eye:eyes) for (auto& entry:eye) if (entry.pts) return true;
        return false;
    }

    // Only complete pairs participate. The timestamp of the later arrival
    // makes the *pair* available. A fence probe must never block the listener.
    template<class Ready>
    int64_t take(std::array<Buffer,2>& output,Ready ready,int64_t now=0,pacing::Pick* timing=nullptr) {
        struct Match { Entry *left,*right; int64_t arrived; };
        std::array<Match,3> matches{};
        unsigned count=0;
        for (auto& l:eyes[0]) for (auto& r:eyes[1]) {
            if (l.pts<=consumed || l.pts!=r.pts) continue;
            unsigned i=count++;
            while (i && matches[i-1].left->pts<l.pts) { matches[i]=matches[i-1]; --i; }
            matches[i]={&l,&r,std::max(l.arrived,r.arrived)};
        }
        bool preferOlder=false;
        if (timing) {
            timing->queued=int(count);
            timing->next=false;
            preferOlder=count>=2 && matches[1].arrived>0 &&
                pacing::keepPair(matches[1].arrived,matches[0].arrived,now,timing->pairWindowNs);
            if (preferOlder) std::swap(matches[0],matches[1]);
        }
        for (unsigned n=0;n<count;n++) {
            auto *left=matches[n].left,*right=matches[n].right;
            if (!ready(left->buffer,right->buffer)) continue;
            if (timing) {
                timing->next=preferOlder && n==0;
                timing->pairArrived=matches[n].arrived;
            }
            consumed=left->pts;
            output[0]=std::move(left->buffer);
            output[1]=std::move(right->buffer);
            for (unsigned i=0;i<2;i++) for (auto& entry:eyes[i]) {
                if (entry.pts && entry.pts<=consumed) {
                    if (entry.pts<consumed) ++dropped[i];
                    entry={};
                }
            }
            ++paired;
            return consumed;
        }
        return 0;
    }
    void clear() {
        for (auto& eye:eyes) for (auto& entry:eye) entry={};
    }
};
