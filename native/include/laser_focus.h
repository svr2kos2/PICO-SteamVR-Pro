#pragma once

#include "psvrp_fusion.h"
#include "dashboard.hpp"

namespace psvrp {

struct LaserSource {
    bool held=false,tip=false,eye=false,trigger=false;
    uint64_t press=0;
    uint32_t gesture=0;
    bool handoff=false;

    void optical(const hands::Snapshot& frame,const routes::Snapshot& sample,int side) {
        eye=frame.hands[side].valid==0x03ffffff && Dashboard::usable(frame,side);
        if (eye) gesture=sample.capture(side ? routes::Right : routes::Left);
    }
};

// One SteamVR LaserMouse, two independent pose selectors. Only edges may
// transfer ownership. In particular, the other hand returning to tracking,
// a sustained grip and physical fallback during occlusion are not pickups.
class LaserFocus {
    int owner=-1,pending=-1;
    LaserSource previous[2]{};
    bool visible=true,opening=true,aiming=false,physicalDrag=false;
    bool awaitingPose[2]{};
    uint32_t capture=0;
    uint64_t claimUntil=0,retry=0,settleUntil=0;
    unsigned attempts=0;
public:
    void rejected(int side) { if (owner==side) capture=0; }
    void update(const LaserSource (&src)[2],uint64_t now,int visibility,
                psvrp::fusion::LaserControl (&out)[2]) {
        if (visibility>=0) {
            visible=visibility!=0;
            opening=aiming=physicalDrag=false;
            capture=0;
            pending=-1;
        }
        const int prior=owner;
        if (owner<0) {
            for (int i:{1,0}) if (src[i].eye || src[i].tip) { owner=i; break; }
        }
        if (capture && !(src[owner].gesture&capture)) capture=0;
        if (physicalDrag && (!src[owner].tip || !src[owner].trigger)) physicalDrag=false;
        const bool busy=capture || physicalDrag;
        int pickup=-1,gesture=-1,button=-1;
        for (int i=0;i<2;++i) {
            const auto& s=src[i];
            if (!s.held) awaitingPose[i]=false;
            else if (!previous[i].held) awaitingPose[i]=true;
            if (s.tip && awaitingPose[i]) { pickup=i; awaitingPose[i]=false; }
            if (s.tip && s.press && s.press!=previous[i].press && (button<0 || s.press>src[button].press))
                button=i;
            // Never synthesize a press on menu entry, after a tracking gap,
            // or when a pinch ignored during another drag remains held.
            if (visible && visibility<0 && (previous[i].eye || s.handoff) && !previous[i].gesture &&
                (s.gesture==routes::Index || s.gesture==routes::Lock) && (gesture<0 || i==owner))
                gesture=i;
        }
        if (busy) {
            if (pickup>=0 && pickup!=owner) pending=pickup;
        } else {
            if (button>=0) {
                owner=button;
                physicalDrag=visible && visibility<0;
            }
            else if (gesture>=0) { owner=gesture; capture=src[gesture].gesture; }
            else if (pickup>=0) owner=pickup;
            else if (pending>=0 && src[pending].tip) owner=pending;
            pending=-1;
        }
        // Pulse SwitchLaserHand for the owner only. Retry on compositor
        // startup, never periodically alternate between two valid rays.
        const bool ready=visible && owner>=0 && (src[owner].eye || src[owner].tip);
        // SteamVR consumes a simultaneous LeftClick as a switch alone.
        // Keep aim captured from the original edge during this short gap.
        // On the same hand the compositor can still be pointing at the
        // previous physical tip for a frame after the pose switches to gaze.
        if (ready && ((owner!=prior && prior>=0) || src[owner].handoff ||
                      src[owner].tip!=previous[owner].tip)) settleUntil=now+35;
        if (!ready || owner!=prior || src[owner].tip!=previous[owner].tip) aiming=false;
        if (ready && (!aiming || (retry && now>=retry))) {
            if (!aiming) attempts=0;
            claimUntil=now+75;
            ++attempts;
            retry=opening && attempts<12 ? now+(attempts==1?350:800) : 0;
            aiming=true;
        }
        for (int i=0;i<2;++i) {
            const bool selected=aiming && owner==i;
            out[i]={true,selected && now<claimUntil,selected ? capture : 0u,
                    selected,selected && now<settleUntil,selected && physicalDrag,visible && !opening,
                    selected && src[i].handoff};
            previous[i]=src[i];
        }
    }
};
} // namespace psvrp
