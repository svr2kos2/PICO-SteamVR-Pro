#pragma once
#include <openxr/openxr.h>
#include <cstddef>
#include <cstdint>
#include <initializer_list>

// The PICO mask is a hint after the projection, separate from background
// alpha. Its lifetime is bounded by this session and by actual XR focus.
class ArmLayer {
    struct Mask {
        uint32_t type=0x4786a3d3;
        const void* next=nullptr;
        uint8_t active=0;
        uint8_t reserved[15]{};
        float opacity=0;
        int64_t timestamp=0;
    } mask;
    struct Hint {
        uint32_t type=0x4786a3cf;
        const Mask* next;
        uint8_t reserved[32]{};
    } hint{0x4786a3cf,&mask};
    static_assert(offsetof(Mask,active)==16 && offsetof(Mask,opacity)==32 &&
                  offsetof(Mask,timestamp)==40 && sizeof(Mask)==48 && sizeof(Hint)==48);
public:
    using Status = XrResult (*)(XrSession,XrBool32);
    using Notify = XrResult (*)(XrSession,uint64_t,uint64_t);
    ArmLayer()=default;
    ArmLayer(const ArmLayer&)=delete;
    ArmLayer& operator=(const ArmLayer&)=delete;
    void bind(XrSession s, Status enable, Notify send) {
        session=s;
        status=enable;
        notify=send;
    }
    bool active() const { return running; }
    bool available() const { return status && notify; }
    XrResult stop() {
        if (!running && !pendingStop) return XR_SUCCESS;
        const XrResult result=status(session,XR_FALSE);
        pendingStop=XR_FAILED(result);
        running=false;
        return result;
    }
    void disable() {
        stop();
        pendingStop=false;
        status=nullptr;
        notify=nullptr;
    }
    void tick(bool requested,int64_t now) {
        if (!requested) { stop(); return; }
        if (!available()) return;
        const bool first=!running;
        if (first || now-lastEnable>=1000000000) {
            if (XR_FAILED(status(session,XR_TRUE))) { disable(); return; }
            lastEnable=now;
            running=true;
            pendingStop=false;
        }
        if (first || now-lastRequest>=50000000) {
            for (uint64_t module:{2,1}) {
                if (XR_FAILED(notify(session,++serial,0x0003000000010001ULL | (module<<32)))) {
                    disable();
                    return;
                }
            }
            lastRequest=now;
        }
    }
    const XrCompositionLayerBaseHeader* header(int64_t now) {
        // Omitting this hint leaves the system's automatic arm effect in
        // control. A room-only frame must explicitly carry a zero mask.
        mask.active=running?1:0;
        mask.opacity=running?1.f:0.f;
        mask.timestamp=now;
        return reinterpret_cast<const XrCompositionLayerBaseHeader*>(&hint);
    }
private:
    XrSession session{};
    Status status{};
    Notify notify{};
    bool running=false, pendingStop=false;
    uint64_t serial=0x500000;
    int64_t lastEnable=0, lastRequest=0;
};
