#pragma once
#include <windows.h>
#include <openxr/openxr.h>
#include <cstdint>
#include <memory>
#include <stdexcept>
#include <vector>

namespace texture_probe {
struct Backend {
    virtual ~Backend() = default;
    virtual const void* binding() const = 0;
    virtual int64_t format(const std::vector<int64_t>& available,bool float16) const = 0;
    virtual void enumerate(XrSwapchain, PFN_xrEnumerateSwapchainImages, uint32_t width,
                           uint32_t height, int64_t format) = 0;
    // Complete the clear on the GPU before an independent reader examines it.
    virtual void paint(XrSwapchain, uint32_t index, uint32_t rgb) = 0;
    virtual void paintPacked(XrSwapchain, uint32_t index, const uint32_t (&rgb)[4]) = 0;
    virtual void initInsets(const std::vector<HANDLE>&) { throw std::runtime_error("unsupported GPU bridge"); }
    virtual void initQueue(HANDLE, HANDLE) { throw std::runtime_error("unsupported GPU fence"); }
    virtual void copyInsets(uint32_t, XrSwapchain, uint32_t, XrSwapchain, uint32_t, uint64_t = 0) {
        throw std::runtime_error("unsupported GPU bridge");
    }
};
std::unique_ptr<Backend> makeD3D11(XrInstance, XrSystemId, PFN_xrGetInstanceProcAddr);
std::unique_ptr<Backend> makeD3D12(XrInstance, XrSystemId, PFN_xrGetInstanceProcAddr);
std::unique_ptr<Backend> makeVulkan(XrInstance, XrSystemId, PFN_xrGetInstanceProcAddr);
}
