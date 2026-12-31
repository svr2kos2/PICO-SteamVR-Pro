#pragma once
#include "geometry.hpp"
#include "pacing.hpp"
#include <media/NdkImageReader.h>
#include <memory>
#include <span>

struct Receiver {
    static constexpr size_t maskBytes=1920*888;
    virtual void start(ANativeWindow* window,ANativeWindow* right)=0;
    virtual bool latch(int64_t ptsUs, Meta& meta,std::span<uint8_t> mask)=0;
    virtual bool decoding90Hz()=0;
    virtual bool futureFrame()=0;
    virtual int pendingImages()=0;
protected:
    ~Receiver()=default;
};

class Renderer {
    struct State;
    std::unique_ptr<State> state;
public:
    Renderer();
    ~Renderer();
    XrGraphicsBindingVulkan2KHR init(XrInstance xr,XrSystemId system,bool legend);
    bool peripheralVrsSupported() const;
    bool opaqueDrawn() const;
    void setup(XrInstance xr,XrSystemId system,XrSession session,Receiver& callback,const VideoLayout& video,
               int retryUs,bool probe);
#ifdef PSVRP_DEBUG_READBACK
    void enableLayerTrial(XrSession session);
    void stopLayerTrial();
#endif
    void acquire(int profile);
    void release();
    enum class Pick { Empty, Waiting, Ready, RetryReady, RetryEmpty };
    Pick pick(Receiver& callback,pacing::Pick& timing,int64_t cutoffNs);
    uint32_t draw(const XrView* views, XrCompositionLayerProjectionView (&projection)[2][2],VideoMix mix);
    void disableDetail();
    void close(XrSession session=XR_NULL_HANDLE);
};
