#pragma once
#include "geometry.hpp"
#include <media/NdkImageReader.h>
#include <memory>

struct Receiver {
    virtual void start(ANativeWindow* window)=0;
    virtual void latch(int64_t ptsUs, Meta& meta)=0;
    virtual bool decoding90Hz()=0;
protected:
    ~Receiver()=default;
};

class Renderer {
    struct State;
    std::unique_ptr<State> state;
public:
    Renderer();
    ~Renderer();
    XrGraphicsBindingVulkan2KHR init(XrInstance xr,XrSystemId system);
    void setup(XrInstance xr,XrSystemId system,XrSession session,Receiver& callback,const VideoLayout& video,
               int retryUs,bool probe);
    void acquire();
    void release();
    enum class Pick { Empty, Waiting, Ready, RetryReady, RetryEmpty };
    Pick pick(Receiver& callback,int64_t& pickedAt,int64_t cutoffNs);
    uint32_t draw(const XrView* views, XrCompositionLayerProjectionView (&projection)[2][2]);
    void disableDetail();
    void close(XrSession session=XR_NULL_HANDLE);
};
