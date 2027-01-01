#include "renderer.hpp"
#include "eye_size.hpp"
#include "stereo_pairs.hpp"
#ifdef PSVRP_DEBUG_READBACK
#include "eye_probe.hpp"
#include "gpu_timing.hpp"
#endif
#include <poll.h>
#include <unistd.h>
#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <mutex>
#include <span>
#include <utility>
#include <android/native_window.h>

namespace {
// stream.frag outputs premultiplied linear light. sRGB storage preserves
// dark codes on write and keeps alpha linear for OpenXR composition.
constexpr VkFormat eyeFormat(std::span<const int64_t> available) {
    for (auto f:{VK_FORMAT_R8G8B8A8_SRGB,VK_FORMAT_B8G8R8A8_SRGB,
                 VK_FORMAT_R8G8B8A8_UNORM,VK_FORMAT_B8G8R8A8_UNORM})
        if (std::find(available.begin(),available.end(),f)!=available.end()) return f;
    return VK_FORMAT_UNDEFINED;
}
static_assert(eyeFormat(std::array<int64_t,2>{VK_FORMAT_R8G8B8A8_UNORM,VK_FORMAT_R8G8B8A8_SRGB})==VK_FORMAT_R8G8B8A8_SRGB);
static_assert(eyeFormat(std::array<int64_t,2>{VK_FORMAT_R8G8B8A8_UNORM,VK_FORMAT_B8G8R8A8_SRGB})==VK_FORMAT_B8G8R8A8_SRGB);
static_assert(eyeFormat(std::array<int64_t,1>{VK_FORMAT_B8G8R8A8_UNORM})==VK_FORMAT_B8G8R8A8_UNORM);
static_assert(eyeFormat({})==VK_FORMAT_UNDEFINED);

// Vulkan 1.1 needs the render pass 2 dependency. Some devices advertise
// shading rates only for attachments, or only for other sample counts.
bool supportsPeripheralVrs(VkInstance instance,VkPhysicalDevice gpu) {
    uint32_t count=0;
    if (vkEnumerateDeviceExtensionProperties(gpu,nullptr,&count,nullptr)!=VK_SUCCESS) return false;
    std::vector<VkExtensionProperties> extensions(count);
    if (vkEnumerateDeviceExtensionProperties(gpu,nullptr,&count,extensions.data())!=VK_SUCCESS) return false;
    auto has=[&](const char* name) {
        return std::any_of(extensions.begin(),extensions.end(),[&](const auto& ext) {
            return !std::strcmp(ext.extensionName,name);
        });
    };
    if (!has(VK_KHR_CREATE_RENDERPASS_2_EXTENSION_NAME) || !has(VK_KHR_FRAGMENT_SHADING_RATE_EXTENSION_NAME))
        return false;
    VkPhysicalDeviceFragmentShadingRateFeaturesKHR rates{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FRAGMENT_SHADING_RATE_FEATURES_KHR};
    VkPhysicalDeviceFeatures2 features{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,&rates};
    vkGetPhysicalDeviceFeatures2(gpu,&features);
    if (!rates.pipelineFragmentShadingRate || !rates.primitiveFragmentShadingRate) return false;

    auto enumerate=reinterpret_cast<PFN_vkGetPhysicalDeviceFragmentShadingRatesKHR>(
        vkGetInstanceProcAddr(instance,"vkGetPhysicalDeviceFragmentShadingRatesKHR"));
    if (!enumerate || enumerate(gpu,&count,nullptr)!=VK_SUCCESS || !count) return false;
    std::vector<VkPhysicalDeviceFragmentShadingRateKHR> sizes(count,{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FRAGMENT_SHADING_RATE_KHR});
    if (enumerate(gpu,&count,sizes.data())!=VK_SUCCESS) return false;
    return std::any_of(sizes.begin(),sizes.end(),[](const auto& rate) {
        return rate.fragmentSize.width==2 && rate.fragmentSize.height==2 && (rate.sampleCounts&VK_SAMPLE_COUNT_1_BIT);
    });
}

struct ReleaseImage {
    int fence=-1;
    void operator()(AImage* image) const { AImage_deleteAsync(image,fence); }
};
using PendingImage=std::unique_ptr<AImage,ReleaseImage>;

// The listener outlives individual sessions. Only the active prefetch
// reader may be acquired here. Detach it under the same lock before delete.
// No renderer, JNI, Vulkan or frame metadata is accessed by the listener.
struct ImageSignal {
    std::mutex lock;
    std::condition_variable ready;
    uint64_t generation=0;
    static ImageSignal& shared() { static ImageSignal s; return s; }
    struct Pending {
        AImage* image{};
        int fd=-1;
        int64_t arrived{};
        void discard() {
            if (image) AImage_deleteAsync(std::exchange(image,nullptr),std::exchange(fd,-1));
        }
    };
    AImageReader* active{};
    Pending older{},latest{};
    AImageReader* stereoReaders[2]{};
    StereoPairs<PendingImage>* stereoQueue{};
    media_status_t stereoError=AMEDIA_OK;

    void setStereo(AImageReader* left,AImageReader* right,StereoPairs<PendingImage>& queue) {
        std::lock_guard guard(lock);
        require(!stereoQueue && !active,"Concurrent decoder readers");
        stereoReaders[0]=left;
        stereoReaders[1]=right;
        stereoError=AMEDIA_OK;
        stereoQueue=&queue;
    }
    void detachStereo(StereoPairs<PendingImage>& queue) {
        std::lock_guard guard(lock);
        if (stereoQueue!=&queue) return;
        stereoReaders[0]=stereoReaders[1]=nullptr;
        stereoQueue=nullptr;
    }
    // Lock held. A full reader is transient while another frame is in
    // flight. The render thread retries after retiring its flight slot.
    bool collectStereo(unsigned eye) {
        if (stereoError!=AMEDIA_OK) return false;
        AImage* image=nullptr;
        int fd=-1;
        const auto result=AImageReader_acquireNextImageAsync(stereoReaders[eye],&image,&fd);
        if (result==AMEDIA_IMGREADER_NO_BUFFER_AVAILABLE || result==AMEDIA_IMGREADER_MAX_IMAGES_ACQUIRED)
            return false;
        if (result!=AMEDIA_OK) { stereoError=result; return false; }
        PendingImage pending(image,ReleaseImage{fd});
        int64_t pts=0;
        stereoError=AImage_getTimestamp(image,&pts);
        if (stereoError!=AMEDIA_OK) return false;
        stereoQueue->push(eye,pts,std::move(pending),nowNs());
        return true;
    }
    // Lock held. The producer can replace an unacquired picture even when
    // acquireNext is used. Take actual buffers on arrival, including fences.
    media_status_t collect() {
        Pending incoming{};
        auto result=AImageReader_acquireNextImageAsync(active,&incoming.image,&incoming.fd);
        if (result!=AMEDIA_OK) return result;
        incoming.arrived=nowNs();
        older.discard();
        older=latest;
        latest=incoming;
        return AMEDIA_OK;
    }
    void enable(AImageReader* reader,bool enabled) {
        std::lock_guard guard(lock);
        if (enabled) {
            require(!active || active==reader,"Concurrent decoder readers");
            active=reader;
        } else if (active==reader) {
            active=nullptr;
            older.discard();
            latest.discard();
        }
    }
    media_status_t take(AImage*& image,int& fd,pacing::Pick& timing) {
        std::lock_guard guard(lock);
        // Cover the race with notification delivery without blocking on a fence.
        const auto result=collect();
        if (result!=AMEDIA_OK && result!=AMEDIA_IMGREADER_NO_BUFFER_AVAILABLE &&
            !(result==AMEDIA_IMGREADER_MAX_IMAGES_ACQUIRED && latest.image)) return result;
        timing.queued=older.image?2:latest.image?1:0;
        if (!latest.image) return AMEDIA_IMGREADER_NO_BUFFER_AVAILABLE;
        timing.next=older.image && pacing::keepPair(older.arrived,latest.arrived,nowNs(),timing.pairWindowNs);
        if (!timing.next) older.discard();
        auto& selected=timing.next?older:latest;
        image=std::exchange(selected.image,nullptr);
        fd=std::exchange(selected.fd,-1);
        return AMEDIA_OK;
    }
    static void notify(void*,AImageReader* reader) {
        auto& s=shared();
        {
            std::lock_guard guard(s.lock);
            if (s.active==reader && reader) s.collect();
            if (s.stereoQueue && reader) {
                if (reader==s.stereoReaders[0]) s.collectStereo(0);
                if (reader==s.stereoReaders[1]) s.collectStereo(1);
            }
            ++s.generation;
        }
        s.ready.notify_one();
    }
};
constexpr uint32_t opaqueFragment[] =
#include "stream.opaque.frag.h"
;
constexpr uint32_t streamFragment[] =
#include "stream.frag.h"
;
constexpr uint32_t streamVertex[] =
#include "stream.vert.h"
;
constexpr uint32_t vrsVertex[] =
#include "stream.vrs.vert.h"
;
constexpr auto bothStages=VK_SHADER_STAGE_VERTEX_BIT|VK_SHADER_STAGE_FRAGMENT_BIT;
constexpr VkImageSubresourceRange colorRange{VK_IMAGE_ASPECT_COLOR_BIT,0,1,0,1};
struct Texture {
    VkDevice device;
    VkImage image{};
    VkDeviceMemory memory{};
    VkImageView view{};
    uint64_t id=0;
    explicit Texture(VkDevice d):device(d) {}
    ~Texture() {
        vkDestroyImageView(device,view,nullptr);
        vkDestroyImage(device,image,nullptr);
        vkFreeMemory(device,memory,nullptr);
    }
};
struct Picture {
    AImage* image{};
    std::shared_ptr<Texture> texture;
    XrVector4f crop{};
    void release() {
        texture.reset();
        if (image) AImage_delete(std::exchange(image,nullptr));
    }
};
struct Frame {
    // A packed stream uses only pictures[0]. One reference always keeps the
    // entire source (including both VID4 buffers) alive until the GPU fence.
    Picture pictures[2]{};
    Meta meta{};
    // The mask follows the same slot lifetime as its two decoder pictures.
    // A slot can be written again only after all GPU users have retired.
    VkDevice device{};
    VkBuffer mask{};
    VkDeviceMemory memory{};
    void* mapped{};
    bool hasMask=false;
    void release() { for (auto& picture:pictures) picture.release(); }
    ~Frame() {
        release();
        if (mapped) vkUnmapMemory(device,memory);
        if (mask) vkDestroyBuffer(device,mask,nullptr);
        if (memory) vkFreeMemory(device,memory,nullptr);
    }
};
struct Flight {
    VkFence fence{};
    VkCommandBuffer cmd{};
    VkDescriptorSet sets[2]{};
    std::shared_ptr<Frame> reading;
};
struct Target { VkImageView view{}; VkFramebuffer fb{}; };
struct Surface {
    VkExtent2D extent{};
    XrSwapchain swap{};
    uint32_t acquired=UINT32_MAX;
    std::vector<Target> targets;
#ifdef PSVRP_DEBUG_READBACK
    std::unique_ptr<EyeProbe> probe;
#endif
    void clear(VkDevice device) {
#ifdef PSVRP_DEBUG_READBACK
        probe.reset();
#endif
        for (auto& t:targets) {
            vkDestroyFramebuffer(device,t.fb,nullptr);
            vkDestroyImageView(device,t.view,nullptr);
        }
        targets.clear();
        if (swap) xrDestroySwapchain(std::exchange(swap,XR_NULL_HANDLE));
    }
    XrResult acquire() {
        XrSwapchainImageAcquireInfo info{XR_TYPE_SWAPCHAIN_IMAGE_ACQUIRE_INFO};
        uint32_t index=0;
        auto result=xrAcquireSwapchainImage(swap,&info,&index);
        if (XR_FAILED(result)) return result;
        XrSwapchainImageWaitInfo wait{XR_TYPE_SWAPCHAIN_IMAGE_WAIT_INFO,nullptr,XR_INFINITE_DURATION};
        do { result=xrWaitSwapchainImage(swap,&wait); } while (result==XR_TIMEOUT_EXPIRED);
        if (XR_FAILED(result)) return result;
        acquired=index;
        return result;
    }
    XrResult release() {
        if (acquired==UINT32_MAX) return XR_SUCCESS;
        acquired=UINT32_MAX;
        XrSwapchainImageReleaseInfo info{XR_TYPE_SWAPCHAIN_IMAGE_RELEASE_INFO};
        return xrReleaseSwapchainImage(swap,&info);
    }
};
}

struct Renderer::State {
    VkInstance instance{};
    VkPhysicalDevice physical{};
    VkDevice device{};
    uint32_t family{};
    VkQueue queue{};
    VkCommandPool pool{};
    VkRenderPass pass{};
    VkPipelineLayout streamLayout{};
    VkPipeline stream{},opaque{};
    bool usedOpaque{};
    VkDescriptorPool descriptors{};
    VkDescriptorSetLayout setLayout{};
    VkSamplerYcbcrConversion conversion{};
    VkSampler sampler{};
    uint64_t external{};
    PFN_vkGetAndroidHardwareBufferPropertiesANDROID properties{};
    VideoLayout video{};
    int retryUs=0;
    Surface wide,detail;
    bool dual=false;
    int lastRotationMode=-1;
    PFN_vkCmdSetFragmentShadingRateKHR setRate{};
    int lastVrs=-1;
    VkFormat format{};
    Flight flights[2]{};
#ifdef PSVRP_DEBUG_READBACK
    Surface halfWide,mediumWide;
    int profile=2;
    GpuTiming gpu;
    int64_t gpuStamp{};
    bool layerTrial=false;
    XrVector2f previousFocus{};
    unsigned focusChanges=0,offAxis=0,centered=0;
#endif
    Surface& activeWide() {
#ifdef PSVRP_DEBUG_READBACK
        if (video.legend) return wide;
        if (profile==3 || profile==4) return halfWide;
        if (profile==5) return mediumWide;
#endif
        return wide;
    }
    size_t next=0;
    AImageReader* reader{};
    AImageReader* rightReader{};
    StereoPairs<PendingImage> pairs;
    unsigned pairAttempts{};
    bool prefetch=false;
    AImage* waiting{};
    int fd=-1;
    std::vector<std::shared_ptr<Texture>> textures;
    std::array<std::shared_ptr<Frame>,3> slots;
    std::shared_ptr<Frame> current;
    uint32_t memoryType(uint32_t mask,VkMemoryPropertyFlags flags) const {
        VkPhysicalDeviceMemoryProperties m{};
        vkGetPhysicalDeviceMemoryProperties(physical,&m);
        for (uint32_t i=0;i<m.memoryTypeCount;i++)
            if ((mask & (1u<<i)) && (m.memoryTypes[i].propertyFlags & flags)==flags) return i;
        throw std::runtime_error("No compatible memory type");
    }
    void pipeline(VkPipelineLayout& layout,VkPipeline& pipe,bool fast=false);
    XrResult createSurface(Surface& surface,XrSession session,projection::Size size,bool probe,const char* name);
    void setupStream(VkAndroidHardwareBufferFormatPropertiesANDROID& fmt);
    std::shared_ptr<Texture> import(AHardwareBuffer* buffer);
    std::shared_ptr<Frame>& available();
    Pick latch(Receiver& callback,pacing::Pick& timing,const std::shared_ptr<Frame>& frame);
    Pick pickLegend(Receiver& callback,pacing::Pick& timing,int64_t cutoffNs);
    void resetWaiting() {
        if (waiting) AImage_deleteAsync(std::exchange(waiting,nullptr),std::exchange(fd,-1));
    }
    ~State() {
        if (rightReader) ImageSignal::shared().detachStereo(pairs);
        if (prefetch) ImageSignal::shared().enable(reader,false);
        if (device) {
            vkDeviceWaitIdle(device);
#ifdef PSVRP_DEBUG_READBACK
            gpu.clear();
            halfWide.clear(device);
            mediumWide.clear(device);
#endif
            for (auto& f:flights) {
                f.reading.reset();
                vkDestroyFence(device,f.fence,nullptr);
            }
            vkDestroyCommandPool(device,pool,nullptr);
            vkDestroyDescriptorPool(device,descriptors,nullptr);
            current.reset();
            slots.fill(nullptr);
            textures.clear();
            resetWaiting();
            pairs.clear();
            if (rightReader) AImageReader_delete(rightReader);
            if (reader) AImageReader_delete(reader);
            vkDestroyPipeline(device,opaque,nullptr);
            vkDestroyPipeline(device,stream,nullptr);
            vkDestroyPipelineLayout(device,streamLayout,nullptr);
            vkDestroyDescriptorSetLayout(device,setLayout,nullptr);
            vkDestroySampler(device,sampler,nullptr);
            vkDestroySamplerYcbcrConversion(device,conversion,nullptr);
            detail.clear(device);
            wide.clear(device);
            vkDestroyRenderPass(device,pass,nullptr);
        }
    }
};
Renderer::Renderer():state(std::make_unique<State>()) {}
Renderer::~Renderer() { close(); }
// The caller destroys the session after swapchain teardown and before device destruction.
void Renderer::close(XrSession session) {
    if (!state) return;
    auto d=state->device;
    auto i=state->instance;
    state.reset();
    if (session) xrDestroySession(session);
    if (d) vkDestroyDevice(d,nullptr);
    if (i) vkDestroyInstance(i,nullptr);
}

bool Renderer::opaqueDrawn() const { return state && state->usedOpaque; }

bool Renderer::peripheralVrsSupported() const {
    return state && state->setRate;
}

XrGraphicsBindingVulkan2KHR Renderer::init(XrInstance xr,XrSystemId system,bool legend) {
    auto& s=*state;
    XrGraphicsRequirementsVulkan2KHR req{XR_TYPE_GRAPHICS_REQUIREMENTS_VULKAN2_KHR};
    CHECK(XR_PROC(xr,xrGetVulkanGraphicsRequirements2KHR)(xr,system,&req));
    require(req.minApiVersionSupported<=XR_MAKE_VERSION(1,1,0) &&
            req.maxApiVersionSupported>=XR_MAKE_VERSION(1,1,0),"OpenXR lacks Vulkan 1.1");
    VkApplicationInfo app{VK_STRUCTURE_TYPE_APPLICATION_INFO};
    app.pApplicationName="PSVRP-XR";
    app.apiVersion=VK_API_VERSION_1_1;
    VkInstanceCreateInfo ci{VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
    ci.pApplicationInfo=&app;
    XrVulkanInstanceCreateInfoKHR vi{XR_TYPE_VULKAN_INSTANCE_CREATE_INFO_KHR};
    vi.systemId=system;
    vi.pfnGetInstanceProcAddr=vkGetInstanceProcAddr;
    vi.vulkanCreateInfo=&ci;
    VkResult result{};
    CHECK(XR_PROC(xr,xrCreateVulkanInstanceKHR)(xr,&vi,&s.instance,&result));
    CHECK(result);
    XrVulkanGraphicsDeviceGetInfoKHR gi{XR_TYPE_VULKAN_GRAPHICS_DEVICE_GET_INFO_KHR};
    gi.systemId=system;
    gi.vulkanInstance=s.instance;
    CHECK(XR_PROC(xr,xrGetVulkanGraphicsDevice2KHR)(xr,&gi,&s.physical));
    uint32_t count=0;
    vkGetPhysicalDeviceQueueFamilyProperties(s.physical,&count,nullptr);
    std::vector<VkQueueFamilyProperties> families(count);
    vkGetPhysicalDeviceQueueFamilyProperties(s.physical,&count,families.data());
    while (s.family<count && !(families[s.family].queueFlags&VK_QUEUE_GRAPHICS_BIT)) s.family++;
    require(s.family<count,"Missing graphics queue");
    const float priority=1.f;
    VkDeviceQueueCreateInfo qi{VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO};
    qi.queueFamilyIndex=s.family;
    qi.queueCount=1;
    qi.pQueuePriorities=&priority;
    VkDeviceCreateInfo dc{VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO};
    dc.queueCreateInfoCount=1;
    dc.pQueueCreateInfos=&qi;
    const char* extensions[]={VK_ANDROID_EXTERNAL_MEMORY_ANDROID_HARDWARE_BUFFER_EXTENSION_NAME,
                              VK_EXT_QUEUE_FAMILY_FOREIGN_EXTENSION_NAME,
                              VK_KHR_CREATE_RENDERPASS_2_EXTENSION_NAME,
                              VK_KHR_FRAGMENT_SHADING_RATE_EXTENSION_NAME};
    VkPhysicalDeviceFragmentShadingRateFeaturesKHR vrs{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FRAGMENT_SHADING_RATE_FEATURES_KHR};
    vrs.pipelineFragmentShadingRate=vrs.primitiveFragmentShadingRate=VK_TRUE;
    VkPhysicalDeviceSamplerYcbcrConversionFeatures yuv{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SAMPLER_YCBCR_CONVERSION_FEATURES};
    yuv.samplerYcbcrConversion=VK_TRUE;
    dc.pNext=&yuv;
    dc.ppEnabledExtensionNames=extensions;
    XrVulkanDeviceCreateInfoKHR di{XR_TYPE_VULKAN_DEVICE_CREATE_INFO_KHR};
    di.systemId=system;
    di.pfnGetInstanceProcAddr=vkGetInstanceProcAddr;
    di.vulkanPhysicalDevice=s.physical;
    di.vulkanCreateInfo=&dc;
    auto create=XR_PROC(xr,xrCreateVulkanDeviceKHR);
    if (legend && supportsPeripheralVrs(s.instance,s.physical)) {
        yuv.pNext=&vrs;
        dc.enabledExtensionCount=4;
        VkDevice candidate{};
        auto xrResult=create(xr,&di,&candidate,&result);
        if (XR_SUCCEEDED(xrResult) && result==VK_SUCCESS) {
            s.device=candidate;
            s.setRate=reinterpret_cast<PFN_vkCmdSetFragmentShadingRateKHR>(
                vkGetDeviceProcAddr(s.device,"vkCmdSetFragmentShadingRateKHR"));
        } else {
            WARN("VID4 VRS device rejected xr=%d vk=%d, retrying without VRS",int(xrResult),int(result));
        }
    }
    if (!s.device) {
        yuv.pNext=nullptr;
        dc.enabledExtensionCount=2;
        CHECK(create(xr,&di,&s.device,&result));
        CHECK(result);
    }
    if (legend) INFO("VID4 VRS supported=%d",int(peripheralVrsSupported()));
    vkGetDeviceQueue(s.device,s.family,0,&s.queue);
    s.properties=reinterpret_cast<PFN_vkGetAndroidHardwareBufferPropertiesANDROID>(
        vkGetDeviceProcAddr(s.device,"vkGetAndroidHardwareBufferPropertiesANDROID"));
    require(s.properties,"No AHardwareBuffer import");
    XrGraphicsBindingVulkan2KHR binding{XR_TYPE_GRAPHICS_BINDING_VULKAN2_KHR};
    binding.instance=s.instance;
    binding.physicalDevice=s.physical;
    binding.device=s.device;
    binding.queueFamilyIndex=s.family;
    return binding;
}

void Renderer::State::pipeline(VkPipelineLayout& layout,VkPipeline& pipe,bool fast) {
    VkPushConstantRange range{bothStages,0,sizeof(Push)};
    VkPipelineLayoutCreateInfo li{VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
    li.pushConstantRangeCount=1;
    li.pPushConstantRanges=&range;
    li.setLayoutCount=1; li.pSetLayouts=&setLayout;
    if (!fast) CHECK(vkCreatePipelineLayout(device,&li,nullptr,&layout));
    VkPipelineShaderStageCreateInfo stages[2]{};
    auto shader=[&](int n,auto& words) {
        VkShaderModuleCreateInfo module{VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO};
        module.codeSize=sizeof(words);
        module.pCode=words;
        stages[n].sType=VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO;
        stages[n].pName="main";
        stages[n].stage=n?VK_SHADER_STAGE_FRAGMENT_BIT:VK_SHADER_STAGE_VERTEX_BIT;
        CHECK(vkCreateShaderModule(device,&module,nullptr,&stages[n].module));
    };
    if (setRate) shader(0,vrsVertex);
    else shader(0,streamVertex);
    try { if (fast) shader(1,opaqueFragment); else shader(1,streamFragment); }
    catch (...) { vkDestroyShaderModule(device,stages[0].module,nullptr); throw; }
    // One negotiated mapping per session, shared by both projection layers.
    const auto profile=aadt_profile::profile(video.renderWidth);
    const uint32_t mapping[]{VkBool32(video.narrowAtlas),VkBool32(video.legend),
                             profile.render,profile.color,profile.outer};
    const VkSpecializationMapEntry keys[]={{0,0,4},{1,4,4},{2,8,4},{3,12,4},{4,16,4}};
    const VkSpecializationInfo sampling{video.legend?5u:1u,keys,sizeof(mapping),mapping};
    if (video.legend) stages[0].pSpecializationInfo=&sampling;
    stages[1].pSpecializationInfo=&sampling;
    VkPipelineVertexInputStateCreateInfo inputs{VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
    VkPipelineInputAssemblyStateCreateInfo ia{VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO};
    ia.topology=VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST;
    VkPipelineViewportStateCreateInfo vp{VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO};
    vp.viewportCount=vp.scissorCount=1;
    constexpr VkDynamicState states[]={VK_DYNAMIC_STATE_VIEWPORT,VK_DYNAMIC_STATE_SCISSOR,
                                       VK_DYNAMIC_STATE_FRAGMENT_SHADING_RATE_KHR};
    VkPipelineDynamicStateCreateInfo dynamic{VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO};
    dynamic.dynamicStateCount=setRate?3:2; dynamic.pDynamicStates=states;
    VkPipelineRasterizationStateCreateInfo rs{VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO};
    rs.lineWidth=1;
    VkPipelineMultisampleStateCreateInfo ms{VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO};
    ms.rasterizationSamples=VK_SAMPLE_COUNT_1_BIT;
    VkPipelineColorBlendAttachmentState a{};
    a.colorWriteMask=15;
    VkPipelineColorBlendStateCreateInfo blend{VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO};
    blend.attachmentCount=1;
    blend.pAttachments=&a;
    VkGraphicsPipelineCreateInfo pi{VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO};
    pi.stageCount=2; pi.pStages=stages; pi.pVertexInputState=&inputs; pi.pInputAssemblyState=&ia;
    pi.pViewportState=&vp; pi.pRasterizationState=&rs; pi.pMultisampleState=&ms;
    pi.pColorBlendState=&blend; pi.layout=layout; pi.renderPass=pass; pi.pDynamicState=&dynamic;
    auto result=vkCreateGraphicsPipelines(device,VK_NULL_HANDLE,1,&pi,nullptr,&pipe);
    for (auto& stage:stages) vkDestroyShaderModule(device,stage.module,nullptr);
    CHECK(result);
}

XrResult Renderer::State::createSurface(Surface& surface,XrSession session,projection::Size size,
                                        [[maybe_unused]] bool probe,const char* name) {
    XrSwapchainCreateInfo ci{XR_TYPE_SWAPCHAIN_CREATE_INFO};
    ci.usageFlags=XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT|XR_SWAPCHAIN_USAGE_SAMPLED_BIT;
    ci.format=format; ci.width=size.width; ci.height=size.height;
    ci.arraySize=2; ci.faceCount=ci.mipCount=ci.sampleCount=1;
#ifdef PSVRP_DEBUG_READBACK
    if (probe) ci.usageFlags|=XR_SWAPCHAIN_USAGE_TRANSFER_SRC_BIT;
#endif
    XrSwapchain handle{};
    auto result=xrCreateSwapchain(session,&ci,&handle);
#ifdef PSVRP_DEBUG_READBACK
    if (probe && XR_FAILED(result) && result!=XR_ERROR_SESSION_LOST && result!=XR_ERROR_INSTANCE_LOST) {
        WARN("EYE_PROBE %s unsupported result=%d, retrying without readback",name,int(result));
        probe=false;
        ci.usageFlags&=~XR_SWAPCHAIN_USAGE_TRANSFER_SRC_BIT;
        result=xrCreateSwapchain(session,&ci,&handle);
    }
#endif
    if (XR_FAILED(result)) return result;
    surface.swap=handle;
    surface.extent={ci.width,ci.height};
    uint32_t count=0;
    CHECK(xrEnumerateSwapchainImages(handle,0,&count,nullptr));
    std::vector<XrSwapchainImageVulkan2KHR> images(count,{XR_TYPE_SWAPCHAIN_IMAGE_VULKAN2_KHR});
    CHECK(xrEnumerateSwapchainImages(handle,count,&count,reinterpret_cast<XrSwapchainImageBaseHeader*>(images.data())));
    surface.targets.resize(count*2);
    for (uint32_t i=0;i<count*2;i++) {
        auto& t=surface.targets[i];
        VkImageViewCreateInfo iv{VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO};
        iv.image=images[i/2].image; iv.viewType=VK_IMAGE_VIEW_TYPE_2D;
        iv.format=format; iv.subresourceRange=colorRange; iv.subresourceRange.baseArrayLayer=i%2;
        CHECK(vkCreateImageView(device,&iv,nullptr,&t.view));
        VkFramebufferCreateInfo fb{VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO};
        fb.renderPass=pass; fb.attachmentCount=1; fb.pAttachments=&t.view;
        fb.width=ci.width; fb.height=ci.height; fb.layers=1;
        CHECK(vkCreateFramebuffer(device,&fb,nullptr,&t.fb));
    }
#ifdef PSVRP_DEBUG_READBACK
    if (probe) {
        try {
            auto sampler=std::make_unique<EyeProbe>(device,format,name);
            sampler->init(images,surface.extent,[this](uint32_t types,VkMemoryPropertyFlags flags) {
                return memoryType(types,flags);
            });
            surface.probe=std::move(sampler);
        } catch (const std::exception& trouble) {
            WARN("EYE_PROBE %s disabled: %s",name,trouble.what());
        }
    }
#endif
    INFO("XR Vulkan eye=%ux%u format=%d buffers=%u layer=%s",ci.width,ci.height,format,count,name);
    return XR_SUCCESS;
}

void Renderer::setup(XrInstance xr,XrSystemId system,XrSession session,Receiver& callback,const VideoLayout& video,int retryUs,
                     bool probe) {
    if (state->reader) {
        // Between XR frames, with the old MediaCodecs stopped. Keep the device
        // bound to this XR session. State teardown retires in-flight pictures,
        // old reader callbacks and swapchains before allocating the new ones.
        require(state->video.legend && video.legend,"Only VID4 supports live resizing");
        auto next=std::make_unique<State>();
        next->instance=state->instance;
        next->physical=state->physical;
        next->device=state->device;
        next->family=state->family;
        next->queue=state->queue;
        next->properties=state->properties;
        next->setRate=state->setRate;
        state=std::move(next);
    }
    auto& s=*state;
    s.video=video;
    const int w=video.width,h=video.height;
    XrViewConfigurationView views[2]{{XR_TYPE_VIEW_CONFIGURATION_VIEW},{XR_TYPE_VIEW_CONFIGURATION_VIEW}};
    uint32_t count=0;
    CHECK(xrEnumerateViewConfigurationViews(xr,system,stereo,2,&count,views));
    require(count==2,"Not stereo");
    XrSystemProperties properties{XR_TYPE_SYSTEM_PROPERTIES};
    CHECK(xrGetSystemProperties(xr,system,&properties));
    auto& graphics=properties.graphicsProperties;
    for (unsigned i=0;i<2;++i) {
        auto& v=views[i];
        INFO("XR limits eye=%u recommended=%ux%u maxRect=%ux%u",i,
             v.recommendedImageRectWidth,v.recommendedImageRectHeight,v.maxImageRectWidth,v.maxImageRectHeight);
    }
    VkPhysicalDeviceProperties gpu{};
    vkGetPhysicalDeviceProperties(s.physical,&gpu);
    auto& limits=gpu.limits;
    projection::Size vkLimit{
        std::min({limits.maxImageDimension2D,limits.maxFramebufferWidth,limits.maxViewportDimensions[0]}),
        std::min({limits.maxImageDimension2D,limits.maxFramebufferHeight,limits.maxViewportDimensions[1]})
    };
    auto sizes=projection::choose(views,graphics,vkLimit,video.renderWidth,video.renderHeight);
    INFO("XR limits maxSwapchain=%ux%u vkLimit=%ux%u combined=%ux%u requested=%ux%u",
         graphics.maxSwapchainImageWidth,graphics.maxSwapchainImageHeight,vkLimit.width,vkLimit.height,
         sizes.limit.width,sizes.limit.height,sizes.selected.width,sizes.selected.height);
    require(sizes.recommended.width && sizes.recommended.height,"Invalid stereo image limits");
    CHECK(xrEnumerateSwapchainFormats(session,0,&count,nullptr));
    std::vector<int64_t> formats(count);
    CHECK(xrEnumerateSwapchainFormats(session,count,&count,formats.data()));
    const auto standard=eyeFormat(formats);
    // Linear RGB10A2 loses shadow precision and quantizes passthrough to four
    // alpha levels. Prefer float for Main10, keep byte readback probes on sRGB.
    const bool fp16=video.tenBit && video.legend && !probe &&
        std::find(formats.begin(),formats.end(),VK_FORMAT_R16G16B16A16_SFLOAT)!=formats.end();
    s.format=fp16?VK_FORMAT_R16G16B16A16_SFLOAT:standard;
    require(s.format!=VK_FORMAT_UNDEFINED,"No compatible RGBA swapchain");
    if (s.format==VK_FORMAT_R8G8B8A8_UNORM || s.format==VK_FORMAT_B8G8R8A8_UNORM)
        WARN("XR sRGB swapchain unavailable, using linear UNORM8");
    const auto profile=aadt_profile::profile(video.renderWidth);
    auto plan=video.legend?projection::legendPlan(graphics,vkLimit,profile):
        projection::layers(sizes,{uint32_t(w/2),uint32_t(h)},video.inner,video.outer,
                           graphics.maxLayerCount,video.narrowAtlas);
    if (video.legend) {
        require(video.renderWidth==video.renderHeight && (profile.validCanvas(w,h) || profile.planarCanvas(w,h)) && !video.narrowAtlas,
                "Unexpected VID4 stereo layout");
        require(plan.wide.width!=0,"VID4 stereo array exceeds OpenXR or Vulkan limits");
        INFO("XR VID4 single projection %ux%u array=2 readers=2 codedEye=%dx%d",
             plan.wide.width,plan.wide.height,w,h);
    } else if (video.narrowAtlas) {
        INFO("XR VID3 narrow atlas %dx%d",w,h);
        if (!plan.detail.width) WARN("XR limits prevent VID3 dual projection, using a single layer");
    }
    VkAttachmentDescription attachment{};
    attachment.samples=VK_SAMPLE_COUNT_1_BIT;
    attachment.loadOp=VK_ATTACHMENT_LOAD_OP_DONT_CARE;
    attachment.storeOp=VK_ATTACHMENT_STORE_OP_STORE;
    attachment.stencilLoadOp=VK_ATTACHMENT_LOAD_OP_DONT_CARE;
    attachment.stencilStoreOp=VK_ATTACHMENT_STORE_OP_DONT_CARE;
    attachment.initialLayout=VK_IMAGE_LAYOUT_UNDEFINED;
    attachment.finalLayout=VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    VkAttachmentReference ref{0,VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL};
    VkSubpassDescription sub{};
    sub.colorAttachmentCount=1; sub.pColorAttachments=&ref;
    VkRenderPassCreateInfo ri{VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO};
    ri.attachmentCount=ri.subpassCount=1; ri.pAttachments=&attachment; ri.pSubpasses=&sub;
    auto createPass=[&] {
        attachment.format=s.format;
        CHECK(vkCreateRenderPass(s.device,&ri,nullptr,&s.pass));
    };
    createPass();
    // A runtime with a single projection, or one that rejects the optional
    // swapchain, gets the original full-resolution path.
    auto recoverable=[](XrResult r) {
        return r==XR_ERROR_LIMIT_REACHED || r==XR_ERROR_OUT_OF_MEMORY ||
               r==XR_ERROR_RUNTIME_FAILURE || r==XR_ERROR_FEATURE_UNSUPPORTED ||
               r==XR_ERROR_SWAPCHAIN_FORMAT_UNSUPPORTED || r==XR_ERROR_VALIDATION_FAILURE;
    };
    if (plan.detail.width && plan.detail.height) {
        auto result=s.createSurface(s.detail,session,plan.detail,probe,"detail");
        if (XR_FAILED(result)) {
            if (!recoverable(result)) checkResult(result,"xrCreateSwapchain(detail)");
            WARN("XR detail swapchain rejected result=%d, using a single layer",int(result));
            plan.wide=sizes.selected;
        } else s.dual=true;
    }
    auto result=s.createSurface(s.wide,session,plan.wide,probe,"wide");
    if (XR_FAILED(result) && recoverable(result) && fp16 && standard!=VK_FORMAT_UNDEFINED) {
        WARN("XR float swapchain rejected result=%d, retrying 8-bit",int(result));
        vkDestroyRenderPass(s.device,s.pass,nullptr);
        s.pass=VK_NULL_HANDLE;
        s.format=standard;
        createPass();
        result=s.createSurface(s.wide,session,plan.wide,probe,"wide");
    }
    if (XR_FAILED(result) && recoverable(result) && s.dual) {
        s.detail.clear(s.device);
        s.dual=false;
        WARN("XR wide swapchain rejected result=%d, retrying without detail",int(result));
        plan.wide=sizes.selected;
        result=s.createSurface(s.wide,session,plan.wide,probe,"wide");
    }
    if (XR_FAILED(result) && !video.legend && recoverable(result) && plan.wide!=sizes.recommended) {
        WARN("XR swapchain rejected result=%d, retrying recommended %ux%u",int(result),
             sizes.recommended.width,sizes.recommended.height);
        result=s.createSurface(s.wide,session,sizes.recommended,probe,"wide");
    }
    checkResult(result,"xrCreateSwapchain(wide)");
    VkCommandPoolCreateInfo cp{VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
    cp.flags=VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT; cp.queueFamilyIndex=s.family;
    CHECK(vkCreateCommandPool(s.device,&cp,nullptr,&s.pool));
    for (auto& f:s.flights) {
        VkCommandBufferAllocateInfo ai{VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO};
        ai.commandPool=s.pool; ai.commandBufferCount=1;
        CHECK(vkAllocateCommandBuffers(s.device,&ai,&f.cmd));
        VkFenceCreateInfo fi{VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
        fi.flags=VK_FENCE_CREATE_SIGNALED_BIT;
        CHECK(vkCreateFence(s.device,&fi,nullptr,&f.fence));
    }
    s.retryUs=retryUs;
    auto makeReader=[&](AImageReader*& reader) {
        CHECK(AImageReader_newWithUsage(w,h,AIMAGE_FORMAT_PRIVATE,AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE,6,&reader));
        if (retryUs) {
            AImageReader_ImageListener listener{nullptr,ImageSignal::notify};
            CHECK(AImageReader_setImageListener(reader,&listener));
        }
        ANativeWindow* window=nullptr;
        CHECK(AImageReader_getWindow(reader,&window));
        return window;
    };
    auto* left=makeReader(s.reader);
    auto* right=video.legend?makeReader(s.rightReader):nullptr;
    if (right) ImageSignal::shared().setStereo(s.reader,s.rightReader,s.pairs);
    INFO("XR decoder retryUs=%d",s.retryUs);
    callback.start(left,right);
}

void Renderer::State::setupStream(VkAndroidHardwareBufferFormatPropertiesANDROID& fmt) {
    external=fmt.externalFormat;
    require(external!=0 && (fmt.formatFeatures&VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT),"Unsampleable decoder output");
    VkExternalFormatANDROID ext{VK_STRUCTURE_TYPE_EXTERNAL_FORMAT_ANDROID,nullptr,external};
    VkSamplerYcbcrConversionCreateInfo ci{VK_STRUCTURE_TYPE_SAMPLER_YCBCR_CONVERSION_CREATE_INFO,&ext};
    ci.ycbcrModel=fmt.suggestedYcbcrModel;
    ci.ycbcrRange=fmt.suggestedYcbcrRange;
    ci.components=fmt.samplerYcbcrConversionComponents;
    ci.xChromaOffset=fmt.suggestedXChromaOffset;
    ci.yChromaOffset=fmt.suggestedYChromaOffset;
    const bool linear=fmt.formatFeatures&VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR_BIT;
    const bool chroma=fmt.formatFeatures&VK_FORMAT_FEATURE_SAMPLED_IMAGE_YCBCR_CONVERSION_LINEAR_FILTER_BIT;
    ci.chromaFilter=linear && chroma?VK_FILTER_LINEAR:VK_FILTER_NEAREST;
    CHECK(vkCreateSamplerYcbcrConversion(device,&ci,nullptr,&conversion));
    VkSamplerYcbcrConversionInfo convert{VK_STRUCTURE_TYPE_SAMPLER_YCBCR_CONVERSION_INFO,nullptr,conversion};
    VkSamplerCreateInfo si{VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO,&convert};
    si.minFilter=si.magFilter=linear && (chroma || (fmt.formatFeatures &
        VK_FORMAT_FEATURE_SAMPLED_IMAGE_YCBCR_CONVERSION_SEPARATE_RECONSTRUCTION_FILTER_BIT))?VK_FILTER_LINEAR:VK_FILTER_NEAREST;
    si.addressModeU=si.addressModeV=si.addressModeW=VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE;
    CHECK(vkCreateSampler(device,&si,nullptr,&sampler));
    INFO("AHB external=%llu model=%d range=%d filter=%d",(unsigned long long)external,ci.ycbcrModel,ci.ycbcrRange,si.magFilter);
    VkDescriptorSetLayoutBinding bindings[]={
        {0,VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,1,VK_SHADER_STAGE_FRAGMENT_BIT,&sampler},
        {1,VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,1,VK_SHADER_STAGE_FRAGMENT_BIT,nullptr}};
    VkDescriptorSetLayoutCreateInfo li{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO};
    li.bindingCount=2; li.pBindings=bindings;
    CHECK(vkCreateDescriptorSetLayout(device,&li,nullptr,&setLayout));
    // One immutable YCbCr sampler can consume multiple pool descriptors.
    const uint32_t sourceCount=video.legend?2:1;
    VkDescriptorPoolSize sizes[]={{VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,8*sourceCount},
                                  {VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,2*sourceCount}};
    VkDescriptorPoolCreateInfo poolInfo{VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO};
    poolInfo.maxSets=2*sourceCount; poolInfo.poolSizeCount=2; poolInfo.pPoolSizes=sizes;
    CHECK(vkCreateDescriptorPool(device,&poolInfo,nullptr,&descriptors));
    for (auto& flight:flights) {
        VkDescriptorSetAllocateInfo ai{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO};
        const VkDescriptorSetLayout layouts[]={setLayout,setLayout};
        ai.descriptorPool=descriptors; ai.descriptorSetCount=sourceCount; ai.pSetLayouts=layouts;
        CHECK(vkAllocateDescriptorSets(device,&ai,flight.sets));
    }
    try {
        pipeline(streamLayout,stream);
    } catch (const std::runtime_error& e) {
        if (!setRate) throw;
        // The immutable sampler is known only when the first image arrives.
        // An optional shader/pipeline failure must still allow full-rate video.
        WARN("VID4 VRS supported=0, falling back to full rate: %s",e.what());
        setRate=nullptr;
        vkDestroyPipeline(device,std::exchange(stream,VK_NULL_HANDLE),nullptr);
        vkDestroyPipelineLayout(device,std::exchange(streamLayout,VK_NULL_HANDLE),nullptr);
        pipeline(streamLayout,stream);
    }
    // Build once on import, not at an A/B transition. A failure disables only
    // the optional pipeline. Both variants bind the same layout and VRS state.
    if (video.legend) {
        try { pipeline(streamLayout,opaque,true); }
        catch (const std::runtime_error& e) {
            vkDestroyPipeline(device,std::exchange(opaque,VK_NULL_HANDLE),nullptr);
            WARN("VID4 opaque path unavailable: %s",e.what());
        }
    }
}

std::shared_ptr<Texture> Renderer::State::import(AHardwareBuffer* buffer) {
    uint64_t id=0;
    require(AHardwareBuffer_getId(buffer,&id)==0,"Missing hardware buffer ID");
    for (auto& t:textures) if (t->id==id) return t;
    if (textures.size()>=(video.legend?32u:16u)) {
        auto it=std::find_if(textures.begin(),textures.end(),[](auto& t){return t.use_count()==1;});
        require(it!=textures.end(),"Too many decoder textures");
        textures.erase(it);
    }
    auto t=std::make_shared<Texture>(device);
    t->id=id;
    AHardwareBuffer_Desc desc{};
    AHardwareBuffer_describe(buffer,&desc);
    VkAndroidHardwareBufferFormatPropertiesANDROID fmt{VK_STRUCTURE_TYPE_ANDROID_HARDWARE_BUFFER_FORMAT_PROPERTIES_ANDROID};
    VkAndroidHardwareBufferPropertiesANDROID props{VK_STRUCTURE_TYPE_ANDROID_HARDWARE_BUFFER_PROPERTIES_ANDROID,&fmt};
    CHECK(properties(device,buffer,&props));
    if (!stream) {
        INFO("Decoder AHB format=0x%x vk=%d dimensions=%ux%u",desc.format,fmt.format,desc.width,desc.height);
        setupStream(fmt);
    }
    require(fmt.externalFormat==external && desc.layers==1,"Decoder changed hardware buffer format");
    VkExternalFormatANDROID ext{VK_STRUCTURE_TYPE_EXTERNAL_FORMAT_ANDROID,nullptr,external};
    VkExternalMemoryImageCreateInfo externalMemory{VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_IMAGE_CREATE_INFO,&ext};
    externalMemory.handleTypes=VK_EXTERNAL_MEMORY_HANDLE_TYPE_ANDROID_HARDWARE_BUFFER_BIT_ANDROID;
    VkImageCreateInfo ci{VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,&externalMemory};
    ci.imageType=VK_IMAGE_TYPE_2D;
    ci.extent={desc.width,desc.height,1};
    ci.arrayLayers=ci.mipLevels=1; ci.samples=VK_SAMPLE_COUNT_1_BIT;
    ci.usage=VK_IMAGE_USAGE_SAMPLED_BIT;
    CHECK(vkCreateImage(device,&ci,nullptr,&t->image));
    VkImportAndroidHardwareBufferInfoANDROID imp{VK_STRUCTURE_TYPE_IMPORT_ANDROID_HARDWARE_BUFFER_INFO_ANDROID,nullptr,buffer};
    VkMemoryDedicatedAllocateInfo dedicated{VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO,&imp,t->image};
    VkMemoryAllocateInfo ai{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,&dedicated};
    ai.allocationSize=props.allocationSize;
    ai.memoryTypeIndex=memoryType(props.memoryTypeBits,0);
    CHECK(vkAllocateMemory(device,&ai,nullptr,&t->memory));
    CHECK(vkBindImageMemory(device,t->image,t->memory,0));
    VkSamplerYcbcrConversionInfo convert{VK_STRUCTURE_TYPE_SAMPLER_YCBCR_CONVERSION_INFO,nullptr,conversion};
    VkImageViewCreateInfo vi{VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,&convert};
    vi.image=t->image; vi.viewType=VK_IMAGE_VIEW_TYPE_2D; vi.subresourceRange=colorRange;
    CHECK(vkCreateImageView(device,&vi,nullptr,&t->view));
    textures.push_back(t);
    return t;
}

std::shared_ptr<Frame>& Renderer::State::available() {
    auto it=std::find_if(slots.begin(),slots.end(),[](auto& f){return !f || !f->pictures[0].image;});
    require(it!=slots.end(),"No free video frame slot");
    if (!*it) {
        *it=std::make_shared<Frame>();
        auto& frame=**it;
        frame.device=device;
        VkBufferCreateInfo bi{VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO};
        bi.size=video.legend?Receiver::maskBytes:sizeof(uint32_t);
        bi.usage=VK_BUFFER_USAGE_STORAGE_BUFFER_BIT;
        CHECK(vkCreateBuffer(device,&bi,nullptr,&frame.mask));
        VkMemoryRequirements req{};
        vkGetBufferMemoryRequirements(device,frame.mask,&req);
        VkMemoryAllocateInfo mi{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO};
        mi.allocationSize=req.size;
        mi.memoryTypeIndex=memoryType(req.memoryTypeBits,
            VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT|VK_MEMORY_PROPERTY_HOST_COHERENT_BIT);
        CHECK(vkAllocateMemory(device,&mi,nullptr,&frame.memory));
        CHECK(vkBindBufferMemory(device,frame.mask,frame.memory,0));
        if (video.legend) CHECK(vkMapMemory(device,frame.memory,0,bi.size,0,&frame.mapped));
    }
    return *it;
}

Renderer::Pick Renderer::State::latch(Receiver& callback,pacing::Pick& timing,const std::shared_ptr<Frame>& frame) {
    int64_t stamp=0;
    for (int i=0;i<(video.legend?2:1);i++) {
        auto& picture=frame->pictures[i];
        AHardwareBuffer* ahb=nullptr;
        int64_t pts=0;
        AImageCropRect r{};
        CHECK(AImage_getTimestamp(picture.image,&pts));
        if (i) require(pts==stamp,"Mismatched stereo timestamps");
        stamp=pts;
        CHECK(AImage_getHardwareBuffer(picture.image,&ahb));
        CHECK(AImage_getCropRect(picture.image,&r));
        AHardwareBuffer_Desc desc{};
        AHardwareBuffer_describe(ahb,&desc);
        require(r.right-r.left==video.width && r.bottom-r.top==video.height && r.left>=0 && r.top>=0 &&
                r.right<=int(desc.width) && r.bottom<=int(desc.height),"Unexpected decoder crop");
        picture.crop={float(r.left)/desc.width,float(r.top)/desc.height,
                      float(video.width)/desc.width,float(video.height)/desc.height};
        picture.texture=import(ahb);
    }
    if (video.legend)
        require(frame->pictures[0].texture!=frame->pictures[1].texture,"Aliased stereo buffers");
    frame->hasMask=callback.latch(stamp/1000,frame->meta,
        {static_cast<uint8_t*>(frame->mapped),video.legend?Receiver::maskBytes:0});
    timing.ptsUs=stamp/1000;
    current=frame;
    return timing.retried?Pick::RetryReady:Pick::Ready;
}

Renderer::Pick Renderer::State::pickLegend(Receiver& callback,pacing::Pick& timing,int64_t cutoffNs) {
    auto& signal=ImageSignal::shared();
    timing.deadline=current && retryUs?pacing::balancedDeadline(timing.start,cutoffNs):0;
    const bool balanced=timing.mode==pacing::Mode::Balanced && current && cutoffNs>0;
    if (!balanced) timing.pairWindowNs=0;
    std::array<PendingImage,2> output{};
    int64_t pts=0;
    ++pairAttempts;
    for (;;) {
        std::unique_lock guard(signal.lock);
        const auto generation=signal.generation;
        if (!timing.retried) timing.carried=pairs.pending();
        // Cover late notifications. Normally both buffers were already
        // acquired by the listener and have independent arrival timestamps.
        for (unsigned eye=0;eye<2;eye++)
            for (unsigned n=0;n<6 && signal.collectStereo(eye);n++) {}
        require(signal.stereoError==AMEDIA_OK,"Stereo image acquisition failed");

        // Probe, never wait, while a callback could need the lock. Prefer
        // a ready pair over waiting on one of the other pair's fences.
        int blocked=-1;
        auto signalled=[&](PendingImage& image) {
            int& fd=image.get_deleter().fence;
            if (fd<0) return true;
            pollfd p{fd,POLLIN,0};
            const int rc=poll(&p,1,0);
            if (!rc || (rc<0 && errno==EINTR)) {
                timing.unsignalled=true;
                if (blocked<0) blocked=fd;
                return false;
            }
            require(rc>0 && (p.revents&POLLIN),"Stereo decoder fence failed");
            ::close(std::exchange(fd,-1));
            return true;
        };
        pts=pairs.take(output,[&](PendingImage& left,PendingImage& right) {
            timing.acquired=nowNs();
            return signalled(left) && signalled(right);
        },nowNs(),&timing);
        if (!timing.retried) timing.empty=!timing.queued;
        if (pts || nowNs()>=timing.deadline) break;
        if (blocked>=0) {
            // A listener may evict the image during this wait. Only the
            // duplicated fence can be used outside the critical section.
            pollfd p{dup(blocked),POLLIN,0};
            require(p.fd>=0,"Cannot duplicate stereo acquire fence");
            guard.unlock();
            const auto left=timing.deadline-nowNs();
            if (left>0) {
                const timespec remaining{left/1000000000,long(left%1000000000)};
                ppoll(&p,1,&remaining,nullptr);
            }
            ::close(p.fd);
        } else {
            guard.unlock();
            if (!callback.futureFrame()) break;
            guard.lock();
            const auto left=timing.deadline-nowNs();
            if (left<=0) break;
            signal.ready.wait_for(guard,std::chrono::nanoseconds(left),[&]{return generation!=signal.generation;});
        }
        timing.retried=true;
    }
    if (pairAttempts%180==0 || (pts && pairs.paired==1)) {
        std::lock_guard guard(signal.lock);
        INFO("XR VID4 picks=%u paired=%u discardedLeft=%u discardedRight=%u",
             pairAttempts,pairs.paired,pairs.dropped[0],pairs.dropped[1]);
    }
    if (!pts) return timing.unsignalled?Pick::Waiting:timing.retried?Pick::RetryEmpty:Pick::Empty;
    auto& frame=available();
    for (unsigned i=0;i<2;i++) frame->pictures[i].image=output[i].release();
    return latch(callback,timing,frame);
}

Renderer::Pick Renderer::pick(Receiver& callback,pacing::Pick& timing,int64_t cutoffNs) {
    auto& s=*state;
    auto& flight=s.flights[s.next%2];
    CHECK(vkWaitForFences(s.device,1,&flight.fence,VK_TRUE,UINT64_MAX));
#ifdef PSVRP_DEBUG_READBACK
    if (s.wide.probe) s.wide.probe->collect(s.next%2);
    if (s.detail.probe) s.detail.probe->collect(s.next%2);
    if (s.layerTrial) timing.gpuNs=s.gpu.collect(s.next%2,timing.gpuTag);
#endif
    flight.reading.reset();
    // One reference per slot, plus one per in-flight submission or displayed source.
    for (auto& slot:s.slots) if (slot && slot.use_count()==1) slot->release();
    if (!s.reader) return Pick::Empty;
    timing.start=nowNs();
#ifdef PSVRP_DEBUG_READBACK
    if (s.layerTrial) s.gpuStamp=timing.start;
#endif
    if (s.video.legend) return s.pickLegend(callback,timing,cutoffNs);
    const bool original=timing.mode==pacing::Mode::Original;
    const bool balanced=timing.mode==pacing::Mode::Balanced && cutoffNs>0 && s.retryUs && s.current;
    if (balanced!=s.prefetch) {
        ImageSignal::shared().enable(s.reader,balanced);
        s.prefetch=balanced;
    }
    timing.deadline=s.current && s.retryUs ? pacing::deadline(timing.start,cutoffNs,s.retryUs) : 0;
    if (balanced) timing.deadline=pacing::balancedDeadline(timing.start,cutoffNs);
    timing.carried=s.waiting!=nullptr;
    if (!s.waiting) {
        auto& signal=ImageSignal::shared();
        const bool allow=timing.deadline>timing.start;
        uint64_t generation=0;
        if (allow) { std::lock_guard guard(signal.lock); generation=signal.generation; }
        auto take=[&] {
            if (balanced) return signal.take(s.waiting,s.fd,timing);
            if (s.current && cutoffNs && timing.mode==pacing::Mode::Carry) {
                timing.queued=callback.pendingImages();
                timing.next=pacing::next(timing.mode,timing.queued);
                if (timing.next) return AImageReader_acquireNextImageAsync(s.reader,&s.waiting,&s.fd);
            }
            return AImageReader_acquireLatestImageAsync(s.reader,&s.waiting,&s.fd);
        };
        auto result=take();
        timing.empty=result==AMEDIA_IMGREADER_NO_BUFFER_AVAILABLE;
        // Never wait for TCP. A released picture can still be in transit to the
        // reader after received==decoded. An old listener wakeup can be empty.
        if (timing.empty && allow && (original ? callback.decoding90Hz() : callback.futureFrame())) {
            do {
                std::unique_lock guard(signal.lock);
                const auto left=timing.deadline-nowNs();
                if (left<=0) break;
                signal.ready.wait_for(guard,std::chrono::nanoseconds(left),[&]{return generation!=signal.generation;});
                generation=signal.generation;
                guard.unlock();
                timing.retried=true;
                result=take();
            } while (!original && result==AMEDIA_IMGREADER_NO_BUFFER_AVAILABLE && nowNs()<timing.deadline);
        }
        if (result==AMEDIA_IMGREADER_NO_BUFFER_AVAILABLE) return timing.retried?Pick::RetryEmpty:Pick::Empty;
        require(result==AMEDIA_OK && s.waiting,"Decoder image acquisition failed");
    }
    if (timing.mode!=pacing::Mode::Original || cutoffNs) timing.acquired=nowNs();
    if (s.fd>=0) {
        pollfd p{s.fd,POLLIN,0};
        int rc=poll(&p,1,0);
        timing.unsignalled=!rc;
        // The acquire fence and reader share ONE deadline. Never touch the
        // buffer before its producer has finished. On timeout it stays owned.
        while (!original && (!rc || (rc<0 && errno==EINTR))) {
            const int64_t left=timing.deadline-nowNs();
            if (left<=0) break;
            const timespec remaining{left/1000000000,long(left%1000000000)};
            rc=ppoll(&p,1,&remaining,nullptr);
            if (!rc) break;
        }
        if (!rc || (rc<0 && errno==EINTR)) return Pick::Waiting;
        require(rc>0 && (p.revents&POLLIN),"Decoder fence failed");
        ::close(std::exchange(s.fd,-1));
    }
    auto& frame=s.available();
    frame->pictures[0].image=std::exchange(s.waiting,nullptr);
    return s.latch(callback,timing,frame);
}

#ifdef PSVRP_DEBUG_READBACK
void Renderer::enableLayerTrial(XrSession session) {
    auto& s=*state;
    if (!s.video.legend) {
        require(s.dual && s.video.narrowAtlas && !s.wide.probe && !s.detail.probe,
                "Layer trial requires a dual VID3 stream without readback");
        const auto [w,h]=s.wide.extent;
        CHECK(s.createSurface(s.halfWide,session,{w/2,h/2},false,"wide50"));
        CHECK(s.createSurface(s.mediumWide,session,{w*3/4,h*3/4},false,"wide75"));
    }
    s.gpu.init(s.physical,s.device,s.family);
    s.layerTrial=true;
}

void Renderer::stopLayerTrial() {
    // Retire the query pool and spare swapchains only after device idle at teardown.
    state->layerTrial=false;
    state->profile=2;
}
#endif

void Renderer::acquire([[maybe_unused]] int profile) {
#ifdef PSVRP_DEBUG_READBACK
    if (state->layerTrial) state->profile=profile;
#endif
    CHECK(state->activeWide().acquire());
}

void Renderer::release() {
    auto detail=state->detail.release();
    auto wide=state->activeWide().release();
    checkResult(detail,"xrReleaseSwapchainImage(detail)");
    checkResult(wide,"xrReleaseSwapchainImage(wide)");
}

void Renderer::disableDetail() {
    // Already submitted images may still be in use. Retire at session teardown.
    state->dual=false;
}

uint32_t Renderer::draw(const XrView* views,XrCompositionLayerProjectionView (&projection)[2][2],VideoMix mix) {
    auto& s=*state;
    auto& f=s.flights[s.next++%2];
    f.reading=s.current;
    auto* frame=f.reading.get();
    require(frame,"Missing decoder image");
    const bool vrs=s.video.legend && s.setRate && frame->meta.peripheralVrs>.5f;
    s.usedOpaque=s.opaque && mix.canUseOpaque(frame->meta,s.video,frame->hasMask);
    const auto layout=s.streamLayout;
    const uint32_t sourceCount=s.video.legend?2:1;
    VkImageMemoryBarrier access[2]{};
    VkDescriptorImageInfo images[2]{};
    VkDescriptorBufferInfo mask{frame->mask,0,VK_WHOLE_SIZE};
    VkWriteDescriptorSet writes[4]{};
    for (uint32_t i=0;i<sourceCount;i++) {
        const auto& texture=frame->pictures[i].texture;
        images[i]={s.sampler,texture->view,VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL};
        writes[i]={VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,nullptr,f.sets[i],0,0,1,
                   VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,&images[i]};
        writes[i+sourceCount]={VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,nullptr,f.sets[i],1,0,1,
                              VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,nullptr,&mask};
        auto& barrier=access[i];
        barrier.sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER;
        barrier.image=texture->image; barrier.subresourceRange=colorRange;
        barrier.srcQueueFamilyIndex=VK_QUEUE_FAMILY_FOREIGN_EXT; barrier.dstQueueFamilyIndex=s.family;
        barrier.oldLayout=VK_IMAGE_LAYOUT_GENERAL; barrier.newLayout=VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
        barrier.dstAccessMask=VK_ACCESS_SHADER_READ_BIT;
    }
    vkUpdateDescriptorSets(s.device,s.usedOpaque?sourceCount:sourceCount*2,writes,0,nullptr);
    ProjectedEye eyes[2]{};
    XrFovf detail[2]{};
    bool dual=s.dual;
#ifdef PSVRP_DEBUG_READBACK
    if (s.profile==1 || s.profile==3) dual=false;
#endif
    for (unsigned i=0;i<2;++i) {
        eyes[i]=project(frame->meta,views[i],i,s.video,frame->pictures[s.video.legend?i:0].crop);
        if (s.video.legend) eyes[i].sampling.settings.w=frame->hasMask?1.f:0.f;
        if (dual && !detailFov(eyes[i].sampling,detail[i],s.video.narrowAtlas)) dual=false;
    }
    if (dual) {
        const auto result=s.detail.acquire();
        if (XR_FAILED(result)) {
#ifdef PSVRP_DEBUG_READBACK
            if (s.layerTrial) checkResult(result,"acquire detail during layer trial");
#endif
            if (result==XR_ERROR_INSTANCE_LOST || result==XR_ERROR_SESSION_LOST)
                checkResult(result,"acquire detail");
            WARN("XR detail image unavailable result=%d, continuing with wide only",int(result));
            disableDetail();
            dual=false;
        }
    }
    CHECK(vkResetCommandBuffer(f.cmd,0));
    VkCommandBufferBeginInfo begin{VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
    begin.flags=VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
    CHECK(vkBeginCommandBuffer(f.cmd,&begin));
#ifdef PSVRP_DEBUG_READBACK
    if (s.layerTrial) s.gpu.begin(f.cmd,(s.next-1)%2,s.gpuStamp);
#endif
    vkCmdPipelineBarrier(f.cmd,VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT,VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT,
                         0,0,nullptr,0,nullptr,sourceCount,access);
    // Packed streams share one binding across all eyes and layers. VID4
    // switches bindings between eyes, keeping a single submission and fence.
    vkCmdBindDescriptorSets(f.cmd,VK_PIPELINE_BIND_POINT_GRAPHICS,layout,0,1,&f.sets[0],0,nullptr);
    auto drawLayer=[&](Surface& surface,unsigned layer) {
        const auto size=surface.extent;
        VkViewport viewport{0,0,float(size.width),float(size.height),0,1};
        VkRect2D rect{{},size};
        vkCmdSetViewport(f.cmd,0,1,&viewport);
        vkCmdSetScissor(f.cmd,0,1,&rect);
        for (uint32_t i=0;i<2;i++) {
            if (s.video.legend && i==1)
                vkCmdBindDescriptorSets(f.cmd,VK_PIPELINE_BIND_POINT_GRAPHICS,layout,0,1,&f.sets[i],0,nullptr);
            auto& p=projection[layer][i];
            p.type=XR_TYPE_COMPOSITION_LAYER_PROJECTION_VIEW;
            p.pose=eyes[i].pose;
            p.fov=layer?detail[i]:eyes[i].fov;
            p.subImage={surface.swap,{{0,0},{int(size.width),int(size.height)}},i};
            auto data=eyes[i].sampling;
            if (s.video.legend) mix.apply(data);
            if (layer) {
                data.fov={tanf(p.fov.angleLeft),tanf(p.fov.angleRight),tanf(p.fov.angleUp),tanf(p.fov.angleDown)};
                data.settings.x=-1.f;
            }
            VkRenderPassBeginInfo ri{VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO};
            ri.renderPass=s.pass; ri.framebuffer=surface.targets.at(surface.acquired*2+i).fb;
            ri.renderArea=rect;
            vkCmdBeginRenderPass(f.cmd,&ri,VK_SUBPASS_CONTENTS_INLINE);
            vkCmdBindPipeline(f.cmd,VK_PIPELINE_BIND_POINT_GRAPHICS,s.usedOpaque?s.opaque:s.stream);
            vkCmdPushConstants(f.cmd,layout,bothStages,0,sizeof(data),&data);
            if (s.setRate) {
                // KEEP forces 1x1. REPLACE selects the per-triangle rate from
                // the vertex shader. The same frame controls both eyes.
                constexpr VkExtent2D full{1,1};
                const VkFragmentShadingRateCombinerOpKHR ops[]{
                    vrs?VK_FRAGMENT_SHADING_RATE_COMBINER_OP_REPLACE_KHR:VK_FRAGMENT_SHADING_RATE_COMBINER_OP_KEEP_KHR,
                    VK_FRAGMENT_SHADING_RATE_COMBINER_OP_KEEP_KHR};
                s.setRate(f.cmd,&full,ops);
            }
            vkCmdDraw(f.cmd,s.video.legend?30*30*6:3,1,0,0);
            vkCmdEndRenderPass(f.cmd);
        }
    };
    drawLayer(s.activeWide(),0);
    if (dual) drawLayer(s.detail,1);
    for (uint32_t i=0;i<sourceCount;i++) {
        auto& barrier=access[i];
        std::swap(barrier.srcQueueFamilyIndex,barrier.dstQueueFamilyIndex);
        std::swap(barrier.oldLayout,barrier.newLayout);
        std::swap(barrier.srcAccessMask,barrier.dstAccessMask);
    }
    vkCmdPipelineBarrier(f.cmd,VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT,VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT,
                         0,0,nullptr,0,nullptr,sourceCount,access);
#ifdef PSVRP_DEBUG_READBACK
    if (s.wide.probe) s.wide.probe->copy(f.cmd,s.wide.acquired,s.next);
    if (dual && s.detail.probe) {
        s.detail.probe->copy(f.cmd,s.detail.acquired,s.next);
        const auto focus=frame->meta.focus[0];
        if (s.next>1 && (focus.x!=s.previousFocus.x || focus.y!=s.previousFocus.y)) ++s.focusChanges;
        s.previousFocus=focus;
        if (focus.x==1440 && focus.y==1332) ++s.centered;
        if (detail[0].angleLeft>0 || detail[0].angleRight<0 ||
            detail[0].angleUp<0 || detail[0].angleDown>0) ++s.offAxis;
        if (s.next==1 || s.next%180==0)
            INFO("XR detail frame=%zu focusChanges=%u offAxis=%u centered=%u",
                 s.next,s.focusChanges,s.offAxis,s.centered);
    }
#endif
#ifdef PSVRP_DEBUG_READBACK
    if (s.layerTrial) s.gpu.end(f.cmd,(s.next-1)%2);
#endif
    CHECK(vkEndCommandBuffer(f.cmd));
    VkSubmitInfo submit{VK_STRUCTURE_TYPE_SUBMIT_INFO};
    submit.commandBufferCount=1; submit.pCommandBuffers=&f.cmd;
    CHECK(vkResetFences(s.device,1,&f.fence));
    CHECK(vkQueueSubmit(s.queue,1,&submit,f.fence));
    if (s.video.legend && s.lastVrs!=int(vrs)) {
        s.lastVrs=int(vrs);
        INFO("VID4 VRS enabled=%d frame=%zu",s.lastVrs,s.next);
    }
    const int mode=s.video.legend || frame->meta.openxrRotation!=0.f;
    if (s.lastRotationMode!=mode) {
        s.lastRotationMode=mode;
        INFO("XR draw rotation=%s frame=%zu layers=%d translation=off",mode?"openxr":"client",s.next,dual?2:1);
    }
    return dual?2:1;
}
