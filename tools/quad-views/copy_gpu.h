#pragma once
#include <windows.h>
#include <d3d12.h>
#include <wrl/client.h>
#include <openxr/openxr.h>
#include <memory>

namespace psvrp_quad {
constexpr unsigned copySlots=12;
struct CopyTarget {
    ID3D12Resource* resource;
    HANDLE handle;
    DXGI_FORMAT format;
    unsigned width,height;
};
class CopyGpu {
public:
    Microsoft::WRL::ComPtr<ID3D12Device> device;
    virtual ~CopyGpu()=default;
    virtual bool init(ID3D12Fence* fence,HANDLE shared)=0;
    virtual bool bind(unsigned slot,const CopyTarget& target)=0;
    // Copy a single rectangle on the application's XR queue, then signal.
    // source is a borrowed ID3D12Resource* or VkImage cast to uint64_t.
    virtual bool copy(unsigned slot,uint64_t source,unsigned x,unsigned y,uint64_t serial)=0;
    virtual void drain() noexcept=0;
};
std::unique_ptr<CopyGpu> makeDx(const XrBaseInStructure* binding);
std::unique_ptr<CopyGpu> makeVk(const XrBaseInStructure* binding,bool timelineEnabled=false);
}
