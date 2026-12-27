#define VK_NO_PROTOTYPES
#define VK_USE_PLATFORM_WIN32_KHR
#define XR_USE_GRAPHICS_API_VULKAN
#include "backend.h"
#include "dimensions.h"
#include <vulkan/vulkan.h>
#include <openxr/openxr_platform.h>
#include <algorithm>
#include <bit>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <stdexcept>
#include <string>
#include <unordered_map>

namespace texture_probe {
namespace {
void check(int result,const char* operation) {
    if(result!=0)throw std::runtime_error(std::string(operation)+" failed: "+std::to_string(result));
}

// No Vulkan SDK or import library is required on the machine running the probe.
struct Loader {
    HMODULE dll=LoadLibraryExW(L"vulkan-1.dll",nullptr,LOAD_LIBRARY_SEARCH_SYSTEM32);
    Loader() { if(!dll)throw std::runtime_error("Missing Vulkan loader"); }
    ~Loader() { FreeLibrary(dll); }
    template<class T> T get(const char* name) const {
        auto proc=GetProcAddress(dll,name);
        if(!proc)throw std::runtime_error(name);
        return std::bit_cast<T>(proc);
    }
};

struct Extensions {
    std::vector<char> text;
    std::vector<const char*> names;
    template<class T> Extensions(XrInstance xr,XrSystemId system,T query) {
        uint32_t size=0;
        check(query(xr,system,0,&size,nullptr),"query extension length");
        if(!size)return;
        text.resize(size);
        check(query(xr,system,size,&size,text.data()),"query extensions");
        char* next=nullptr;
        for(auto p=strtok_s(text.data()," ",&next);p;p=strtok_s(nullptr," ",&next))names.push_back(p);
    }
    void require(const char* name) {
        for(auto p:names)if(!std::strcmp(p,name))return;
        names.push_back(name);
    }
};

struct Vulkan final : Backend {
    Loader loader;
#define VK_PROC(fn) PFN_##fn fn=loader.get<PFN_##fn>(#fn)
    VK_PROC(vkCreateInstance);
    VK_PROC(vkDestroyInstance);
    VK_PROC(vkGetPhysicalDeviceQueueFamilyProperties);
    VK_PROC(vkGetPhysicalDeviceProperties);
    VK_PROC(vkCreateDevice);
    VK_PROC(vkDestroyDevice);
    VK_PROC(vkGetDeviceQueue);
    VK_PROC(vkGetDeviceProcAddr);
    VK_PROC(vkCreateImage);
    VK_PROC(vkDestroyImage);
    VK_PROC(vkGetImageMemoryRequirements);
    VK_PROC(vkAllocateMemory);
    VK_PROC(vkFreeMemory);
    VK_PROC(vkBindImageMemory);
    VK_PROC(vkCmdPipelineBarrier);
    VK_PROC(vkCmdCopyImage);
    VK_PROC(vkCreateSemaphore);
    VK_PROC(vkDestroySemaphore);
    VK_PROC(vkCreateFence);
    VK_PROC(vkDestroyFence);
    VK_PROC(vkWaitForFences);
    VK_PROC(vkResetFences);
    VK_PROC(vkCreateCommandPool);
    VK_PROC(vkDestroyCommandPool);
    VK_PROC(vkAllocateCommandBuffers);
    VK_PROC(vkResetCommandPool);
    VK_PROC(vkBeginCommandBuffer);
    VK_PROC(vkCreateRenderPass);
    VK_PROC(vkDestroyRenderPass);
    VK_PROC(vkCreateImageView);
    VK_PROC(vkDestroyImageView);
    VK_PROC(vkCreateFramebuffer);
    VK_PROC(vkDestroyFramebuffer);
    VK_PROC(vkCmdBeginRenderPass);
    VK_PROC(vkCmdClearAttachments);
    VK_PROC(vkCmdEndRenderPass);
    VK_PROC(vkEndCommandBuffer);
    VK_PROC(vkQueueSubmit);
    VK_PROC(vkQueueWaitIdle);
#undef VK_PROC
    XrGraphicsBindingVulkanKHR graphics{XR_TYPE_GRAPHICS_BINDING_VULKAN_KHR};
    VkQueue queue{};
    VkCommandPool pool{};
    VkCommandBuffer commands{};
    VkRenderPass pass{};
    VkFormat colorFormat{};
    struct Chain {
        std::vector<XrSwapchainImageVulkanKHR> images;
        VkExtent2D extent{};
    };
    std::unordered_map<XrSwapchain,Chain> chains;
    struct Inset {
        VkImage image{};
        VkDeviceMemory memory{};
    };
    std::vector<Inset> insets;
    PFN_vkGetMemoryWin32HandlePropertiesKHR handleProperties{};
    PFN_vkImportSemaphoreWin32HandleKHR importSemaphore{};
    VkSemaphore gateSemaphore{},doneSemaphore{};
    VkFence copyComplete{};
    bool pending{};

    ~Vulkan() override {
        if(pending)vkQueueWaitIdle(queue);
        if(copyComplete)vkDestroyFence(graphics.device,copyComplete,nullptr);
        if(doneSemaphore)vkDestroySemaphore(graphics.device,doneSemaphore,nullptr);
        if(gateSemaphore)vkDestroySemaphore(graphics.device,gateSemaphore,nullptr);
        if(pool)vkDestroyCommandPool(graphics.device,pool,nullptr);
        if(pass)vkDestroyRenderPass(graphics.device,pass,nullptr);
        for(auto& slot:insets) {
            if(slot.image)vkDestroyImage(graphics.device,slot.image,nullptr);
            if(slot.memory)vkFreeMemory(graphics.device,slot.memory,nullptr);
        }
        if(graphics.device)vkDestroyDevice(graphics.device,nullptr);
        if(graphics.instance)vkDestroyInstance(graphics.instance,nullptr);
    }
    void init(XrInstance xr,XrSystemId system,PFN_xrGetInstanceProcAddr get) {
        auto resolve=[&](const char* name){
            PFN_xrVoidFunction p{};
            check(get(xr,name,&p),name);
            if(!p)throw std::runtime_error(name);
            return p;
        };
#define XR_PROC(fn) auto fn=std::bit_cast<PFN_##fn>(resolve(#fn))
        XR_PROC(xrGetVulkanGraphicsRequirementsKHR);
        XR_PROC(xrGetVulkanInstanceExtensionsKHR);
        XR_PROC(xrGetVulkanDeviceExtensionsKHR);
        XR_PROC(xrGetVulkanGraphicsDeviceKHR);
#undef XR_PROC
        XrGraphicsRequirementsVulkanKHR req{XR_TYPE_GRAPHICS_REQUIREMENTS_VULKAN_KHR};
        check(xrGetVulkanGraphicsRequirementsKHR(xr,system,&req),"xrGetVulkanGraphicsRequirementsKHR");
        VkApplicationInfo app{VK_STRUCTURE_TYPE_APPLICATION_INFO};
        app.pApplicationName="PSVRP texture probe";
        wchar_t mode[2]{};
        const bool timing=GetEnvironmentVariableW(L"PSVRP_TIMING_PROBE",mode,2)==1 && mode[0]==L'1';
        const bool queued=timing && GetEnvironmentVariableW(L"PSVRP_TIMING_QUEUE",mode,2)==1 && mode[0]==L'1';
        const auto requested=queued?XR_MAKE_VERSION(1,2,0):XR_MAKE_VERSION(1,1,0);
        const auto version=std::clamp(requested,req.minApiVersionSupported,req.maxApiVersionSupported);
        app.apiVersion=VK_MAKE_VERSION(XR_VERSION_MAJOR(version),XR_VERSION_MINOR(version),0);
        if(timing && app.apiVersion<VK_API_VERSION_1_1)
            throw std::runtime_error("Vulkan timing probe requires Vulkan 1.1");
        Extensions instanceExt(xr,system,xrGetVulkanInstanceExtensionsKHR);
        VkInstanceCreateInfo ci{VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
        ci.pApplicationInfo=&app;
        ci.enabledExtensionCount=uint32_t(instanceExt.names.size());
        ci.ppEnabledExtensionNames=instanceExt.names.data();
        check(vkCreateInstance(&ci,nullptr,&graphics.instance),"vkCreateInstance");
        check(xrGetVulkanGraphicsDeviceKHR(xr,system,graphics.instance,&graphics.physicalDevice),
              "xrGetVulkanGraphicsDeviceKHR");
        VkPhysicalDeviceProperties props{};
        vkGetPhysicalDeviceProperties(graphics.physicalDevice,&props);
        std::printf("Vulkan GPU=%s\n",props.deviceName);
        uint32_t count=0;
        vkGetPhysicalDeviceQueueFamilyProperties(graphics.physicalDevice,&count,nullptr);
        std::vector<VkQueueFamilyProperties> families(count);
        vkGetPhysicalDeviceQueueFamilyProperties(graphics.physicalDevice,&count,families.data());
        auto family=std::find_if(families.begin(),families.end(),[](const auto& f){
            return f.queueCount && (f.queueFlags&VK_QUEUE_GRAPHICS_BIT);
        });
        if(family==families.end())throw std::runtime_error("No Vulkan graphics queue");
        graphics.queueFamilyIndex=uint32_t(family-families.begin());
        const float priority=1;
        VkDeviceQueueCreateInfo q{VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO};
        q.queueFamilyIndex=graphics.queueFamilyIndex;
        q.queueCount=1;
        q.pQueuePriorities=&priority;
        Extensions deviceExt(xr,system,xrGetVulkanDeviceExtensionsKHR);
        if(timing)deviceExt.require(VK_KHR_EXTERNAL_MEMORY_WIN32_EXTENSION_NAME);
        VkDeviceCreateInfo dc{VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO};
        VkPhysicalDeviceTimelineSemaphoreFeatures timelines{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_TIMELINE_SEMAPHORE_FEATURES};
        if(queued) {
            if(app.apiVersion<VK_API_VERSION_1_2 || props.apiVersion<VK_API_VERSION_1_2)
                throw std::runtime_error("Vulkan GPU queue timing requires Vulkan 1.2");
            deviceExt.require(VK_KHR_EXTERNAL_SEMAPHORE_WIN32_EXTENSION_NAME);
            timelines.timelineSemaphore=VK_TRUE;
            dc.pNext=&timelines;
        }
        dc.queueCreateInfoCount=1;
        dc.pQueueCreateInfos=&q;
        dc.enabledExtensionCount=uint32_t(deviceExt.names.size());
        dc.ppEnabledExtensionNames=deviceExt.names.data();
        check(vkCreateDevice(graphics.physicalDevice,&dc,nullptr,&graphics.device),"vkCreateDevice");
        if(timing) {
            handleProperties=std::bit_cast<PFN_vkGetMemoryWin32HandlePropertiesKHR>(
                vkGetDeviceProcAddr(graphics.device,"vkGetMemoryWin32HandlePropertiesKHR"));
            if(!handleProperties)throw std::runtime_error("Vulkan Win32 external memory unavailable");
        }
        if(queued) {
            importSemaphore=std::bit_cast<PFN_vkImportSemaphoreWin32HandleKHR>(
                vkGetDeviceProcAddr(graphics.device,"vkImportSemaphoreWin32HandleKHR"));
            if(!importSemaphore)throw std::runtime_error("Vulkan Win32 external semaphore unavailable");
        }
        vkGetDeviceQueue(graphics.device,graphics.queueFamilyIndex,0,&queue);
        VkCommandPoolCreateInfo pc{VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
        pc.queueFamilyIndex=graphics.queueFamilyIndex;
        check(vkCreateCommandPool(graphics.device,&pc,nullptr,&pool),"vkCreateCommandPool");
        VkCommandBufferAllocateInfo alloc{VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO};
        alloc.commandPool=pool;
        alloc.level=VK_COMMAND_BUFFER_LEVEL_PRIMARY;
        alloc.commandBufferCount=1;
        check(vkAllocateCommandBuffers(graphics.device,&alloc,&commands),"vkAllocateCommandBuffers");
    }
    const void* binding() const override { return &graphics; }
    int64_t format(const std::vector<int64_t>& available,bool float16) const override {
        // Require the application's native format. Falling back to RGBA8
        // would hide failures in the FP16 texture copy and sampling path.
        if(float16) {
            constexpr int64_t fp16=VK_FORMAT_R16G16B16A16_SFLOAT;
            if(std::find(available.begin(),available.end(),fp16)==available.end())
                throw std::runtime_error("Vulkan RGBA16F swapchain format not available");
            return fp16;
        }
        for(auto f:{VK_FORMAT_R8G8B8A8_UNORM,VK_FORMAT_R8G8B8A8_SRGB,VK_FORMAT_B8G8R8A8_UNORM,VK_FORMAT_B8G8R8A8_SRGB})
            if(std::find(available.begin(),available.end(),int64_t(f))!=available.end())return f;
        throw std::runtime_error("No Vulkan RGBA8 or BGRA8 swapchain format");
    }
    void createPass(VkFormat fmt) {
        colorFormat=fmt;
        VkAttachmentDescription color{};
        color.format=fmt;
        color.samples=VK_SAMPLE_COUNT_1_BIT;
        color.loadOp=VK_ATTACHMENT_LOAD_OP_CLEAR;
        color.storeOp=VK_ATTACHMENT_STORE_OP_STORE;
        color.stencilLoadOp=VK_ATTACHMENT_LOAD_OP_DONT_CARE;
        color.stencilStoreOp=VK_ATTACHMENT_STORE_OP_DONT_CARE;
        color.initialLayout=VK_IMAGE_LAYOUT_UNDEFINED;
        color.finalLayout=VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
        VkAttachmentReference ref{0,color.finalLayout};
        VkSubpassDescription sub{};
        sub.pipelineBindPoint=VK_PIPELINE_BIND_POINT_GRAPHICS;
        sub.colorAttachmentCount=1;
        sub.pColorAttachments=&ref;
        VkRenderPassCreateInfo ci{VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO};
        ci.attachmentCount=ci.subpassCount=1;
        ci.pAttachments=&color;
        ci.pSubpasses=&sub;
        check(vkCreateRenderPass(graphics.device,&ci,nullptr,&pass),"vkCreateRenderPass");
    }
    void enumerate(XrSwapchain chain,PFN_xrEnumerateSwapchainImages enumerateImages,
                   uint32_t w,uint32_t h,int64_t fmt) override {
        if(!pass)createPass(VkFormat(fmt));
        if(colorFormat!=fmt)throw std::runtime_error("Mixed Vulkan swapchain formats");
        auto& c=chains[chain];
        c.extent={w,h};
        uint32_t count=0;
        check(enumerateImages(chain,0,&count,nullptr),"count VkImages");
        c.images.assign(count,{XR_TYPE_SWAPCHAIN_IMAGE_VULKAN_KHR});
        check(enumerateImages(chain,count,&count,reinterpret_cast<XrSwapchainImageBaseHeader*>(c.images.data())),
              "enumerate VkImages");
    }
    void paint(XrSwapchain chain,uint32_t index,uint32_t rgb) override {
        draw(chain,index,&rgb,1);
    }
    void paintPacked(XrSwapchain chain,uint32_t index,const uint32_t (&rgb)[4]) override {
        draw(chain,index,rgb,4);
    }
    void begin() {
        if(pending) {
            // Only wait when the command pool is about to be reused. The
            // runtime may have already submitted other work to this queue.
            check(vkWaitForFences(graphics.device,1,&copyComplete,VK_TRUE,5'000'000'000ULL),"inset queue completion");
            pending=false;
            check(vkResetFences(graphics.device,1,&copyComplete),"reset inset completion");
        }
        check(vkResetCommandPool(graphics.device,pool,0),"vkResetCommandPool");
        VkCommandBufferBeginInfo info{VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
        info.flags=VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
        check(vkBeginCommandBuffer(commands,&info),"vkBeginCommandBuffer");
    }
    void submit(uint64_t serial=0) {
        check(vkEndCommandBuffer(commands),"vkEndCommandBuffer");
        VkSubmitInfo info{VK_STRUCTURE_TYPE_SUBMIT_INFO};
        info.commandBufferCount=1;
        info.pCommandBuffers=&commands;
        if(!serial) {
            check(vkQueueSubmit(queue,1,&info,VK_NULL_HANDLE),"vkQueueSubmit");
            check(vkQueueWaitIdle(queue),"vkQueueWaitIdle");
            return;
        }
        if(!copyComplete)throw std::runtime_error("Missing Vulkan queue timing fences");
        VkTimelineSemaphoreSubmitInfo values{VK_STRUCTURE_TYPE_TIMELINE_SEMAPHORE_SUBMIT_INFO,nullptr,
                                             1,&serial,1,&serial};
        const VkPipelineStageFlags stages=VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
        info.pNext=&values;
        info.waitSemaphoreCount=info.signalSemaphoreCount=1;
        info.pWaitSemaphores=&gateSemaphore;
        info.pWaitDstStageMask=&stages;
        info.pSignalSemaphores=&doneSemaphore;
        check(vkQueueSubmit(queue,1,&info,copyComplete),"submit queued insets");
        pending=true;
    }
    void initInsets(const std::vector<HANDLE>& slots) override {
        if(!handleProperties || slots.empty() || !insets.empty())
            throw std::runtime_error("Invalid Vulkan inset initialization");
        constexpr auto type=VK_EXTERNAL_MEMORY_HANDLE_TYPE_D3D12_RESOURCE_BIT;
        VkExternalMemoryImageCreateInfo ext{VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_IMAGE_CREATE_INFO,nullptr,type};
        VkImageCreateInfo image{VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,&ext};
        image.imageType=VK_IMAGE_TYPE_2D;
        image.format=VK_FORMAT_R8G8B8A8_UNORM;
        image.extent={2*width[2],height[2],1};
        image.mipLevels=image.arrayLayers=1;
        image.samples=VK_SAMPLE_COUNT_1_BIT;
        image.tiling=VK_IMAGE_TILING_OPTIMAL;
        image.usage=VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT|VK_IMAGE_USAGE_TRANSFER_DST_BIT|VK_IMAGE_USAGE_SAMPLED_BIT;
        image.sharingMode=VK_SHARING_MODE_EXCLUSIVE;
        insets.resize(slots.size());
        for(size_t i=0;i<slots.size();++i) {
            auto& slot=insets[i];
            VkMemoryWin32HandlePropertiesKHR props{VK_STRUCTURE_TYPE_MEMORY_WIN32_HANDLE_PROPERTIES_KHR};
            check(handleProperties(graphics.device,type,slots[i],&props),"inset NT handle properties");
            check(vkCreateImage(graphics.device,&image,nullptr,&slot.image),"inset image");
            VkMemoryRequirements req{};
            vkGetImageMemoryRequirements(graphics.device,slot.image,&req);
            const auto bits=req.memoryTypeBits & props.memoryTypeBits;
            if(!bits)throw std::runtime_error("No matching Vulkan memory type for D3D12 texture");
            VkMemoryDedicatedAllocateInfo dedicated{VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO,nullptr,slot.image};
            // The caller owns the NT handles, including after a successful import.
            VkImportMemoryWin32HandleInfoKHR importInfo{VK_STRUCTURE_TYPE_IMPORT_MEMORY_WIN32_HANDLE_INFO_KHR,
                                                       &dedicated,type,slots[i]};
            VkMemoryAllocateInfo alloc{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,&importInfo,
                                       req.size,uint32_t(std::countr_zero(bits))};
            check(vkAllocateMemory(graphics.device,&alloc,nullptr,&slot.memory),"import D3D12 inset");
            check(vkBindImageMemory(graphics.device,slot.image,slot.memory,0),"bind D3D12 inset");
        }
    }
    void initQueue(HANDLE gate,HANDLE done) override {
        if(!importSemaphore || insets.empty() || gateSemaphore || !gate || !done || gate==done)
            throw std::runtime_error("Invalid Vulkan queue initialization");
        auto importFence=[&](HANDLE handle,VkSemaphore& semaphore) {
            VkSemaphoreTypeCreateInfo timeline{VK_STRUCTURE_TYPE_SEMAPHORE_TYPE_CREATE_INFO,nullptr,
                                               VK_SEMAPHORE_TYPE_TIMELINE,0};
            VkSemaphoreCreateInfo create{VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO,&timeline};
            check(vkCreateSemaphore(graphics.device,&create,nullptr,&semaphore),"create timeline semaphore");
            // Permanent payload import. The caller keeps ownership of the NT handle.
            VkImportSemaphoreWin32HandleInfoKHR win{VK_STRUCTURE_TYPE_IMPORT_SEMAPHORE_WIN32_HANDLE_INFO_KHR,
                nullptr,semaphore,0,VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_D3D12_FENCE_BIT,handle};
            check(importSemaphore(graphics.device,&win),"import timeline fence");
        };
        importFence(gate,gateSemaphore);
        importFence(done,doneSemaphore);
        VkFenceCreateInfo create{VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
        check(vkCreateFence(graphics.device,&create,nullptr,&copyComplete),"create command pool reuse fence");
    }
    void copyInsets(uint32_t slot,XrSwapchain l,uint32_t li,XrSwapchain r,uint32_t ri,uint64_t serial=0) override {
        if(colorFormat!=VK_FORMAT_R8G8B8A8_UNORM && colorFormat!=VK_FORMAT_R8G8B8A8_SRGB)
            throw std::runtime_error("Expected RGBA8 Vulkan insets");
        const bool packed=l==r;
        const auto& dst=insets.at(slot);
        const auto source=[&](XrSwapchain chain,uint32_t index) {
            const auto& c=chains.at(chain);
            if(c.extent.width!=(packed?packedWidth:width[2]) ||
               c.extent.height!=(packed?height[0]:height[2]))
                throw std::runtime_error("Unexpected Vulkan inset dimensions");
            return c.images.at(index).image;
        };
        const VkImage src[2]{source(l,li),source(r,ri)};
        if(packed && li!=ri)throw std::runtime_error("Packed Vulkan swapchain index mismatch");
        begin();
        auto barrier=[&](VkImage img,VkImageLayout oldLayout,VkImageLayout newLayout,
                         VkAccessFlags before,VkAccessFlags after,
                         uint32_t from=VK_QUEUE_FAMILY_IGNORED,uint32_t to=VK_QUEUE_FAMILY_IGNORED) {
            VkImageMemoryBarrier b{VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,nullptr,before,after,
                                   oldLayout,newLayout,from,to,img,{VK_IMAGE_ASPECT_COLOR_BIT,0,1,0,1}};
            vkCmdPipelineBarrier(commands,VK_PIPELINE_STAGE_ALL_COMMANDS_BIT,VK_PIPELINE_STAGE_ALL_COMMANDS_BIT,
                                 0,0,nullptr,0,nullptr,1,&b);
        };
        constexpr auto color=VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
        constexpr auto read=VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
        constexpr auto write=VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
        const uint32_t family=graphics.queueFamilyIndex;
        // The owner only recycles free slots. Both halves are fully overwritten.
        barrier(dst.image,VK_IMAGE_LAYOUT_UNDEFINED,write,0,VK_ACCESS_TRANSFER_WRITE_BIT,
                VK_QUEUE_FAMILY_EXTERNAL,family);
        for(unsigned i=0;i<2;i++) {
            if(!packed || i==0)
                barrier(src[i],color,read,VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT,VK_ACCESS_TRANSFER_READ_BIT);
            VkImageCopy region{};
            region.srcSubresource=region.dstSubresource={VK_IMAGE_ASPECT_COLOR_BIT,0,0,1};
            region.srcOffset.x=packed?int32_t(left[i+2]):0;
            region.dstOffset.x=int32_t(i*width[2]);
            region.extent={width[2],height[2],1};
            vkCmdCopyImage(commands,src[i],read,dst.image,write,1,&region);
            if(!packed || i==1)
                barrier(src[i],read,color,VK_ACCESS_TRANSFER_READ_BIT,VK_ACCESS_MEMORY_READ_BIT);
        }
        barrier(dst.image,write,VK_IMAGE_LAYOUT_GENERAL,VK_ACCESS_TRANSFER_WRITE_BIT,0,
                family,VK_QUEUE_FAMILY_EXTERNAL);
        submit(serial);
    }
    void draw(XrSwapchain chain,uint32_t index,const uint32_t* rgb,uint32_t count) {
        const auto& c=chains.at(chain);
        // No view into an OpenXR-owned image survives this call.
        struct Target {
            Vulkan& vk;
            VkImageView view{};
            VkFramebuffer fb{};
            ~Target() {
                if(fb)vk.vkDestroyFramebuffer(vk.graphics.device,fb,nullptr);
                if(view)vk.vkDestroyImageView(vk.graphics.device,view,nullptr);
            }
        } target{*this};
        VkImageViewCreateInfo vi{VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO};
        vi.image=c.images.at(index).image;
        vi.viewType=VK_IMAGE_VIEW_TYPE_2D;
        vi.format=colorFormat;
        vi.subresourceRange={VK_IMAGE_ASPECT_COLOR_BIT,0,1,0,1};
        check(vkCreateImageView(graphics.device,&vi,nullptr,&target.view),"vkCreateImageView");
        VkFramebufferCreateInfo fi{VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO};
        fi.renderPass=pass;
        fi.attachmentCount=fi.layers=1;
        fi.pAttachments=&target.view;
        fi.width=c.extent.width;
        fi.height=c.extent.height;
        check(vkCreateFramebuffer(graphics.device,&fi,nullptr,&target.fb),"vkCreateFramebuffer");
        const bool srgb=colorFormat==VK_FORMAT_R8G8B8A8_SRGB || colorFormat==VK_FORMAT_B8G8R8A8_SRGB;
        auto component=[&](uint32_t v) {
            const float x=float(v&255)/255.f;
            if(!srgb)return x;
            return x<=0.04045f?x/12.92f:std::pow((x+0.055f)/1.055f,2.4f);
        };
        begin();
        VkClearValue background{};
        background.color.float32[3]=1.f;
        VkRenderPassBeginInfo render{VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO};
        render.renderPass=pass;
        render.framebuffer=target.fb;
        render.renderArea.extent=c.extent;
        render.clearValueCount=1;
        render.pClearValues=&background;
        vkCmdBeginRenderPass(commands,&render,VK_SUBPASS_CONTENTS_INLINE);
        if(quadPattern.frame) {
            quadPattern.draw(count,[&](uint32_t x,uint32_t y,uint32_t w,uint32_t h,uint32_t color) {
                VkClearAttachment clear{};
                clear.aspectMask=VK_IMAGE_ASPECT_COLOR_BIT;
                clear.clearValue.color={{component(color>>16),component(color>>8),component(color),1.f}};
                VkClearRect rect{{{int32_t(x),int32_t(y)},{w,h}},0,1};
                vkCmdClearAttachments(commands,1,&clear,1,&rect);
            });
        } else for(uint32_t i=0;i<count;i++){
            VkClearAttachment clear{};
            clear.aspectMask=VK_IMAGE_ASPECT_COLOR_BIT;
            clear.clearValue.color={{component(rgb[i]>>16),component(rgb[i]>>8),component(rgb[i]),1.f}};
            VkClearRect rect{render.renderArea,0,1};
            if(count==4)rect.rect={{int32_t(left[i]),0},{width[i],height[i]}};
            vkCmdClearAttachments(commands,1,&clear,1,&rect);
        }
        vkCmdEndRenderPass(commands);
        submit();
    }
};
}

std::unique_ptr<Backend> makeVulkan(XrInstance xr,XrSystemId system,PFN_xrGetInstanceProcAddr get) {
    auto vk=std::make_unique<Vulkan>();
    vk->init(xr,system,get);
    return vk;
}
}
