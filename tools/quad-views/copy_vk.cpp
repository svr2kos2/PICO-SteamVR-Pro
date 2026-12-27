#define VK_NO_PROTOTYPES
#define VK_USE_PLATFORM_WIN32_KHR
#define XR_USE_GRAPHICS_API_VULKAN
#include "copy_gpu.h"
#include <vulkan/vulkan.h>
#include <openxr/openxr_platform.h>
#include <dxgi1_4.h>
#include <bit>
#include <cstring>

namespace psvrp_quad {
namespace {
VkFormat imageFormat(DXGI_FORMAT format) {
    switch(format) {
    case DXGI_FORMAT_R8G8B8A8_UNORM:      return VK_FORMAT_R8G8B8A8_UNORM;
    case DXGI_FORMAT_R8G8B8A8_UNORM_SRGB: return VK_FORMAT_R8G8B8A8_SRGB;
    case DXGI_FORMAT_B8G8R8A8_UNORM:      return VK_FORMAT_B8G8R8A8_UNORM;
    case DXGI_FORMAT_B8G8R8A8_UNORM_SRGB: return VK_FORMAT_B8G8R8A8_SRGB;
    case DXGI_FORMAT_R16G16B16A16_FLOAT: return VK_FORMAT_R16G16B16A16_SFLOAT;
    default: return VK_FORMAT_UNDEFINED;
    }
}

// Borrow the application's device and OpenXR queue. Only the copy commands,
// imported resources and completion primitives belong to the layer.
class VulkanCopy final : public CopyGpu {
    VkPhysicalDevice physical{};
    PFN_vkGetPhysicalDeviceImageFormatProperties2 imageProperties{};
    VkDevice gpu{};
    VkQueue queue{};
    uint32_t family{};
    VkCommandPool pool{};
    VkSemaphore signal{};
    bool timeline{};
    uint64_t previous{};
    struct Slot {
        VkImage image{};
        VkDeviceMemory memory{};
        VkExtent3D extent{};
    } slots[copySlots]{};
    // D3D12 can already report a slot ready while the VkFence associated
    // with the same submission is still pending. Rotate commands separately
    // with a spare entry, so immediately recycling a texture never stalls.
    static constexpr unsigned batchCount=copySlots+1;
    unsigned next{};
    struct Batch {
        VkCommandBuffer commands{};
        VkFence complete{};
        bool pending{};
    } batches[batchCount]{};

#define DEVICE_COMMANDS(X) \
    X(vkGetDeviceQueue) X(vkCreateCommandPool) X(vkDestroyCommandPool) X(vkAllocateCommandBuffers) \
    X(vkCreateSemaphore) X(vkDestroySemaphore) X(vkImportSemaphoreWin32HandleKHR) \
    X(vkCreateFence) X(vkDestroyFence) X(vkGetFenceStatus) X(vkWaitForFences) X(vkResetFences) \
    X(vkCreateImage) X(vkDestroyImage) X(vkGetImageMemoryRequirements) X(vkBindImageMemory) \
    X(vkAllocateMemory) X(vkFreeMemory) X(vkGetMemoryWin32HandlePropertiesKHR) \
    X(vkBeginCommandBuffer) X(vkCmdPipelineBarrier) X(vkCmdCopyImage) X(vkEndCommandBuffer) X(vkQueueSubmit)
#define FIELD(fn) PFN_##fn fn{};
    DEVICE_COMMANDS(FIELD)
#undef FIELD

public:
    bool attach(const XrGraphicsBindingVulkanKHR& xr,bool timelineEnabled) {
        // Both XR_KHR_vulkan_enable and enable2 use this binding layout.
        auto module=GetModuleHandleW(L"vulkan-1.dll");
        if(!module || !xr.instance || !xr.physicalDevice || !xr.device)return false;
        auto gip=std::bit_cast<PFN_vkGetInstanceProcAddr>(GetProcAddress(module,"vkGetInstanceProcAddr"));
        if(!gip)return false;
        auto props=std::bit_cast<PFN_vkGetPhysicalDeviceProperties2>(gip(xr.instance,"vkGetPhysicalDeviceProperties2"));
        auto get=std::bit_cast<PFN_vkGetDeviceProcAddr>(gip(xr.instance,"vkGetDeviceProcAddr"));
        auto semaphoreProperties=std::bit_cast<PFN_vkGetPhysicalDeviceExternalSemaphoreProperties>(
            gip(xr.instance,"vkGetPhysicalDeviceExternalSemaphoreProperties"));
        imageProperties=std::bit_cast<PFN_vkGetPhysicalDeviceImageFormatProperties2>(
            gip(xr.instance,"vkGetPhysicalDeviceImageFormatProperties2"));
        if(!props || !get || !semaphoreProperties || !imageProperties)return false;
        physical=xr.physicalDevice;
        VkPhysicalDeviceIDProperties id{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES};
        VkPhysicalDeviceProperties2 info{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,&id};
        props(physical,&info);
        if(!id.deviceLUIDValid || info.properties.apiVersion<VK_API_VERSION_1_1)return false;
        VkSemaphoreTypeCreateInfo type{VK_STRUCTURE_TYPE_SEMAPHORE_TYPE_CREATE_INFO,nullptr,
                                       VK_SEMAPHORE_TYPE_TIMELINE,0};
        VkPhysicalDeviceExternalSemaphoreInfo query{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_SEMAPHORE_INFO,
            timelineEnabled?&type:nullptr,VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_D3D12_FENCE_BIT};
        VkExternalSemaphoreProperties support{VK_STRUCTURE_TYPE_EXTERNAL_SEMAPHORE_PROPERTIES};
        semaphoreProperties(physical,&query,&support);
        if(!(support.externalSemaphoreFeatures&VK_EXTERNAL_SEMAPHORE_FEATURE_IMPORTABLE_BIT))return false;
        gpu=xr.device;
        family=xr.queueFamilyIndex;
        timeline=timelineEnabled;
#define RESOLVE(fn) fn=std::bit_cast<PFN_##fn>(get(gpu,#fn)); if(!fn)return false;
        DEVICE_COMMANDS(RESOLVE)
#undef RESOLVE
#undef DEVICE_COMMANDS
        vkGetDeviceQueue(gpu,family,xr.queueIndex,&queue);
        if(!queue)return false;
        LUID luid{};
        static_assert(sizeof(luid)==sizeof(id.deviceLUID));
        std::memcpy(&luid,id.deviceLUID,sizeof(luid));
        Microsoft::WRL::ComPtr<IDXGIFactory4> factory;
        Microsoft::WRL::ComPtr<IDXGIAdapter1> adapter;
        return SUCCEEDED(CreateDXGIFactory1(IID_PPV_ARGS(&factory))) &&
               SUCCEEDED(factory->EnumAdapterByLuid(luid,IID_PPV_ARGS(&adapter))) &&
               SUCCEEDED(D3D12CreateDevice(adapter.Get(),D3D_FEATURE_LEVEL_11_0,IID_PPV_ARGS(&device)));
    }
    ~VulkanCopy() override {
        drain();
        if(pool)vkDestroyCommandPool(gpu,pool,nullptr);
        if(signal)vkDestroySemaphore(gpu,signal,nullptr);
        for(auto& b:batches)if(b.complete)vkDestroyFence(gpu,b.complete,nullptr);
        for(auto& s:slots) {
            if(s.image)vkDestroyImage(gpu,s.image,nullptr);
            if(s.memory)vkFreeMemory(gpu,s.memory,nullptr);
        }
    }
    void drain() noexcept override {
        // Only the layer's own submissions must finish before swapchain
        // destruction. Do not stall unrelated work on the game's queue.
        for(auto& b:batches)if(b.pending) {
            if(vkWaitForFences(gpu,1,&b.complete,VK_TRUE,UINT64_MAX)==VK_SUCCESS &&
               vkResetFences(gpu,1,&b.complete)==VK_SUCCESS)b.pending=false;
        }
    }
    bool init(ID3D12Fence*,HANDLE shared) override {
        if(pool || !shared)return false;
        VkCommandPoolCreateInfo pc{VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,nullptr,
                                   VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT,family};
        if(vkCreateCommandPool(gpu,&pc,nullptr,&pool)!=VK_SUCCESS)return false;
        VkCommandBufferAllocateInfo cmd{VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,nullptr,pool,
                                        VK_COMMAND_BUFFER_LEVEL_PRIMARY,batchCount};
        VkCommandBuffer buffers[batchCount]{};
        if(vkAllocateCommandBuffers(gpu,&cmd,buffers)!=VK_SUCCESS)return false;
        VkFenceCreateInfo fc{VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
        for(unsigned i=0;i<batchCount;i++) {
            batches[i].commands=buffers[i];
            if(vkCreateFence(gpu,&fc,nullptr,&batches[i].complete)!=VK_SUCCESS)return false;
        }
        VkSemaphoreTypeCreateInfo type{VK_STRUCTURE_TYPE_SEMAPHORE_TYPE_CREATE_INFO,nullptr,
                                       VK_SEMAPHORE_TYPE_TIMELINE,0};
        VkSemaphoreCreateInfo ci{VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO,timeline?&type:nullptr};
        if(vkCreateSemaphore(gpu,&ci,nullptr,&signal)!=VK_SUCCESS)return false;
        VkImportSemaphoreWin32HandleInfoKHR imp{VK_STRUCTURE_TYPE_IMPORT_SEMAPHORE_WIN32_HANDLE_INFO_KHR,
            nullptr,signal,0,VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_D3D12_FENCE_BIT,shared};
        return vkImportSemaphoreWin32HandleKHR(gpu,&imp)==VK_SUCCESS;
    }
    bool bind(unsigned slot,const CopyTarget& target) override {
        auto format=imageFormat(target.format);
        if(slot>=copySlots || slots[slot].image || !pool || !target.handle || !target.width ||
           !target.height || format==VK_FORMAT_UNDEFINED)return false;
        auto& s=slots[slot];
        constexpr auto type=VK_EXTERNAL_MEMORY_HANDLE_TYPE_D3D12_RESOURCE_BIT;
        VkMemoryWin32HandlePropertiesKHR props{VK_STRUCTURE_TYPE_MEMORY_WIN32_HANDLE_PROPERTIES_KHR};
        if(vkGetMemoryWin32HandlePropertiesKHR(gpu,type,target.handle,&props)!=VK_SUCCESS)return false;
        s.extent={target.width,target.height,1};
        VkExternalMemoryImageCreateInfo ext{VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_IMAGE_CREATE_INFO,nullptr,type};
        VkImageCreateInfo image{VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,&ext};
        image.imageType=VK_IMAGE_TYPE_2D;
        image.format=format;
        image.extent=s.extent;
        image.mipLevels=image.arrayLayers=1;
        image.samples=VK_SAMPLE_COUNT_1_BIT;
        image.tiling=VK_IMAGE_TILING_OPTIMAL;
        image.usage=VK_IMAGE_USAGE_TRANSFER_DST_BIT|VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT|VK_IMAGE_USAGE_SAMPLED_BIT;
        image.sharingMode=VK_SHARING_MODE_EXCLUSIVE;
        VkPhysicalDeviceExternalImageFormatInfo external{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_IMAGE_FORMAT_INFO,
                                                        nullptr,type};
        VkPhysicalDeviceImageFormatInfo2 query{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_FORMAT_INFO_2,&external,
                                               format,image.imageType,image.tiling,image.usage,image.flags};
        VkExternalImageFormatProperties support{VK_STRUCTURE_TYPE_EXTERNAL_IMAGE_FORMAT_PROPERTIES};
        VkImageFormatProperties2 result{VK_STRUCTURE_TYPE_IMAGE_FORMAT_PROPERTIES_2,&support};
        if(imageProperties(physical,&query,&result)!=VK_SUCCESS ||
           !(support.externalMemoryProperties.externalMemoryFeatures&VK_EXTERNAL_MEMORY_FEATURE_IMPORTABLE_BIT) ||
           target.width>result.imageFormatProperties.maxExtent.width ||
           target.height>result.imageFormatProperties.maxExtent.height)return false;
        if(vkCreateImage(gpu,&image,nullptr,&s.image)!=VK_SUCCESS)return false;
        VkMemoryRequirements req{};
        vkGetImageMemoryRequirements(gpu,s.image,&req);
        auto bits=req.memoryTypeBits & props.memoryTypeBits;
        if(!bits)return false;
        VkMemoryDedicatedAllocateInfo dedicated{VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO,nullptr,s.image};
        // Win32 NT handles stay with the caller after import.
        VkImportMemoryWin32HandleInfoKHR imp{VK_STRUCTURE_TYPE_IMPORT_MEMORY_WIN32_HANDLE_INFO_KHR,
                                             &dedicated,type,target.handle};
        VkMemoryAllocateInfo alloc{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,&imp,req.size,
                                   uint32_t(std::countr_zero(bits))};
        return vkAllocateMemory(gpu,&alloc,nullptr,&s.memory)==VK_SUCCESS &&
               vkBindImageMemory(gpu,s.image,s.memory,0)==VK_SUCCESS;
    }
    bool copy(unsigned slot,uint64_t source,unsigned x,unsigned y,uint64_t serial) override {
        if(slot>=copySlots || !source || !slots[slot].memory || serial<=previous || serial==UINT64_MAX ||
           x>INT32_MAX || y>INT32_MAX)return false;
        const auto& s=slots[slot];
        auto& b=batches[next];
        if(b.pending) {
            if(vkGetFenceStatus(gpu,b.complete)!=VK_SUCCESS ||
               vkResetFences(gpu,1,&b.complete)!=VK_SUCCESS)return false;
            b.pending=false;
        }
        VkCommandBufferBeginInfo begin{VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,nullptr,
                                       VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT};
        if(vkBeginCommandBuffer(b.commands,&begin)!=VK_SUCCESS)return false;
        constexpr auto color=VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
        constexpr auto read=VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
        constexpr auto write=VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
        constexpr auto ignored=VK_QUEUE_FAMILY_IGNORED;
        constexpr auto external=VK_QUEUE_FAMILY_EXTERNAL;
        constexpr VkImageSubresourceRange range{VK_IMAGE_ASPECT_COLOR_BIT,0,1,0,1};
        VkImage src=std::bit_cast<VkImage>(source);
        const auto transition=[&](VkImageMemoryBarrier from,VkImageMemoryBarrier to) {
            const VkImageMemoryBarrier both[]{from,to};
            vkCmdPipelineBarrier(b.commands,VK_PIPELINE_STAGE_ALL_COMMANDS_BIT,VK_PIPELINE_STAGE_ALL_COMMANDS_BIT,
                                 0,0,nullptr,0,nullptr,2,both);
        };
        // The destination slot is free and fully overwritten. The XR image
        // must be returned to the runtime's expected attachment layout.
        transition({VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,nullptr,VK_ACCESS_MEMORY_WRITE_BIT,
                    VK_ACCESS_TRANSFER_READ_BIT,color,read,ignored,ignored,src,range},
                   {VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,nullptr,0,VK_ACCESS_TRANSFER_WRITE_BIT,
                    VK_IMAGE_LAYOUT_UNDEFINED,write,external,family,s.image,range});
        VkImageCopy region{};
        region.srcSubresource=region.dstSubresource={VK_IMAGE_ASPECT_COLOR_BIT,0,0,1};
        region.srcOffset={int32_t(x),int32_t(y),0};
        region.extent=s.extent;
        vkCmdCopyImage(b.commands,src,read,s.image,write,1,&region);
        transition({VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,nullptr,VK_ACCESS_TRANSFER_READ_BIT,
                    VK_ACCESS_MEMORY_READ_BIT|VK_ACCESS_MEMORY_WRITE_BIT,read,color,ignored,ignored,src,range},
                   {VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,nullptr,VK_ACCESS_TRANSFER_WRITE_BIT,0,
                    write,VK_IMAGE_LAYOUT_GENERAL,family,external,s.image,range});
        if(vkEndCommandBuffer(b.commands)!=VK_SUCCESS)return false;

        // enable1 does not expose the application's enabled device features.
        // Its Win32 extension can also signal D3D12 fence values on a binary
        // semaphore. Consume the last signal before re-signaling that object.
        const uint32_t wait=(!timeline && previous)?1u:0u;
        VkD3D12FenceSubmitInfoKHR legacy{VK_STRUCTURE_TYPE_D3D12_FENCE_SUBMIT_INFO_KHR,nullptr,
                                         wait,&previous,1,&serial};
        VkTimelineSemaphoreSubmitInfo values{VK_STRUCTURE_TYPE_TIMELINE_SEMAPHORE_SUBMIT_INFO,nullptr,
                                             0,nullptr,1,&serial};
        const VkPipelineStageFlags stages=VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
        VkSubmitInfo submit{VK_STRUCTURE_TYPE_SUBMIT_INFO,timeline?static_cast<const void*>(&values):&legacy,
                            wait,&signal,&stages,1,&b.commands,1,&signal};
        if(vkQueueSubmit(queue,1,&submit,b.complete)!=VK_SUCCESS)return false;
        b.pending=true;
        next=(next+1)%batchCount;
        previous=serial;
        return true;
    }
};
} // namespace

std::unique_ptr<CopyGpu> makeVk(const XrBaseInStructure* binding,bool timelineEnabled) {
    if(!binding || binding->type!=XR_TYPE_GRAPHICS_BINDING_VULKAN_KHR)return {};
    auto vk=std::make_unique<VulkanCopy>();
    if(!vk->attach(*reinterpret_cast<const XrGraphicsBindingVulkanKHR*>(binding),timelineEnabled))return {};
    return vk;
}
} // namespace psvrp_quad
