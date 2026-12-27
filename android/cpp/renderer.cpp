#include "renderer.hpp"
#include "eye_size.hpp"
#ifdef PSVRP_DEBUG_READBACK
#include "eye_probe.hpp"
#endif
#include <poll.h>
#include <unistd.h>
#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <mutex>
#include <utility>
#include <android/native_window.h>

namespace {
// Reader callbacks can be delivered during shutdown. They only signal a
// process-lifetime condition and never touch a renderer, image, or JNI object.
struct ImageSignal {
    std::mutex lock;
    std::condition_variable ready;
    uint64_t generation=0;
    static ImageSignal& shared() { static ImageSignal s; return s; }
    static void notify(void*,AImageReader*) {
        auto& s=shared();
        { std::lock_guard guard(s.lock); ++s.generation; }
        s.ready.notify_one();
    }
};
constexpr uint32_t streamFragment[] =
#include "stream.frag.h"
;
constexpr uint32_t streamVertex[] =
#include "stream.vert.h"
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
struct Frame {
    AImage* image{};
    std::shared_ptr<Texture> texture;
    Meta meta{};
    XrVector4f crop{};
    void release() {
        texture.reset();
        if (image) AImage_delete(std::exchange(image,nullptr));
    }
    ~Frame() { release(); }
};
struct Flight {
    VkFence fence{};
    VkCommandBuffer cmd{};
    VkDescriptorSet set{};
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
    VkPipeline stream{};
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
    VkFormat format{};
    Flight flights[2]{};
#ifdef PSVRP_DEBUG_READBACK
    XrVector2f previousFocus{};
    unsigned focusChanges=0,offAxis=0,centered=0;
#endif
    size_t next=0;
    AImageReader* reader{};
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
    void pipeline(VkPipelineLayout& layout,VkPipeline& pipe);
    XrResult createSurface(Surface& surface,XrSession session,projection::Size size,bool probe,const char* name);
    void setupStream(VkAndroidHardwareBufferFormatPropertiesANDROID& fmt);
    std::shared_ptr<Texture> import(AHardwareBuffer* buffer);
    void resetWaiting() {
        if (waiting) AImage_deleteAsync(std::exchange(waiting,nullptr),std::exchange(fd,-1));
    }
    ~State() {
        if (device) {
            vkDeviceWaitIdle(device);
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
            if (reader) AImageReader_delete(reader);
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

XrGraphicsBindingVulkan2KHR Renderer::init(XrInstance xr,XrSystemId system) {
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
                              VK_EXT_QUEUE_FAMILY_FOREIGN_EXTENSION_NAME};
    VkPhysicalDeviceSamplerYcbcrConversionFeatures yuv{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SAMPLER_YCBCR_CONVERSION_FEATURES};
    yuv.samplerYcbcrConversion=VK_TRUE;
    dc.pNext=&yuv;
    dc.enabledExtensionCount=2;
    dc.ppEnabledExtensionNames=extensions;
    XrVulkanDeviceCreateInfoKHR di{XR_TYPE_VULKAN_DEVICE_CREATE_INFO_KHR};
    di.systemId=system;
    di.pfnGetInstanceProcAddr=vkGetInstanceProcAddr;
    di.vulkanPhysicalDevice=s.physical;
    di.vulkanCreateInfo=&dc;
    CHECK(XR_PROC(xr,xrCreateVulkanDeviceKHR)(xr,&di,&s.device,&result));
    CHECK(result);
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

void Renderer::State::pipeline(VkPipelineLayout& layout,VkPipeline& pipe) {
    VkPushConstantRange range{bothStages,0,sizeof(Push)};
    VkPipelineLayoutCreateInfo li{VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
    li.pushConstantRangeCount=1;
    li.pPushConstantRanges=&range;
    li.setLayoutCount=1; li.pSetLayouts=&setLayout;
    CHECK(vkCreatePipelineLayout(device,&li,nullptr,&layout));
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
    shader(0,streamVertex);
    try { shader(1,streamFragment); }
    catch (...) { vkDestroyShaderModule(device,stages[0].module,nullptr); throw; }
    VkPipelineVertexInputStateCreateInfo inputs{VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
    VkPipelineInputAssemblyStateCreateInfo ia{VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO};
    ia.topology=VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST;
    VkPipelineViewportStateCreateInfo vp{VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO};
    vp.viewportCount=vp.scissorCount=1;
    constexpr VkDynamicState states[]={VK_DYNAMIC_STATE_VIEWPORT,VK_DYNAMIC_STATE_SCISSOR};
    VkPipelineDynamicStateCreateInfo dynamic{VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO};
    dynamic.dynamicStateCount=2; dynamic.pDynamicStates=states;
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
    for (auto f:{VK_FORMAT_R8G8B8A8_UNORM,VK_FORMAT_B8G8R8A8_UNORM})
        if (std::find(formats.begin(),formats.end(),f)!=formats.end()) {s.format=f; break;}
    require(s.format!=VK_FORMAT_UNDEFINED,"No UNORM RGBA swapchain");
    auto plan=projection::layers(sizes,{uint32_t(w/2),uint32_t(h)},video.inner,video.outer,graphics.maxLayerCount);
    VkAttachmentDescription attachment{};
    attachment.format=s.format;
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
    CHECK(vkCreateRenderPass(s.device,&ri,nullptr,&s.pass));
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
    if (XR_FAILED(result) && recoverable(result) && s.dual) {
        s.detail.clear(s.device);
        s.dual=false;
        WARN("XR wide swapchain rejected result=%d, retrying without detail",int(result));
        plan.wide=sizes.selected;
        result=s.createSurface(s.wide,session,plan.wide,probe,"wide");
    }
    if (XR_FAILED(result) && recoverable(result) && plan.wide!=sizes.recommended) {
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
    CHECK(AImageReader_newWithUsage(w,h,AIMAGE_FORMAT_PRIVATE,AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE,6,&s.reader));
    if (retryUs) {
        s.retryUs=retryUs;
        AImageReader_ImageListener listener{nullptr,ImageSignal::notify};
        CHECK(AImageReader_setImageListener(s.reader,&listener));
    }
    INFO("XR decoder retryUs=%d",s.retryUs);
    ANativeWindow* window=nullptr;
    CHECK(AImageReader_getWindow(s.reader,&window));
    callback.start(window);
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
        {0,VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,1,VK_SHADER_STAGE_FRAGMENT_BIT,&sampler}};
    VkDescriptorSetLayoutCreateInfo li{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO};
    li.bindingCount=1; li.pBindings=bindings;
    CHECK(vkCreateDescriptorSetLayout(device,&li,nullptr,&setLayout));
    VkDescriptorPoolSize sizes[]={{VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,8}};
    VkDescriptorPoolCreateInfo poolInfo{VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO};
    poolInfo.maxSets=2; poolInfo.poolSizeCount=1; poolInfo.pPoolSizes=sizes;
    CHECK(vkCreateDescriptorPool(device,&poolInfo,nullptr,&descriptors));
    for (auto& flight:flights) {
        VkDescriptorSetAllocateInfo ai{VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO};
        ai.descriptorPool=descriptors; ai.descriptorSetCount=1; ai.pSetLayouts=&setLayout;
        CHECK(vkAllocateDescriptorSets(device,&ai,&flight.set));
    }
    pipeline(streamLayout,stream);
}

std::shared_ptr<Texture> Renderer::State::import(AHardwareBuffer* buffer) {
    uint64_t id=0;
    require(AHardwareBuffer_getId(buffer,&id)==0,"Missing hardware buffer ID");
    for (auto& t:textures) if (t->id==id) return t;
    if (textures.size()>=16) {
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
    if (!stream) setupStream(fmt);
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

Renderer::Pick Renderer::pick(Receiver& callback,int64_t& pickedAt,int64_t cutoffNs) {
    auto& s=*state;
    auto& flight=s.flights[s.next%2];
    CHECK(vkWaitForFences(s.device,1,&flight.fence,VK_TRUE,UINT64_MAX));
#ifdef PSVRP_DEBUG_READBACK
    if (s.wide.probe) s.wide.probe->collect(s.next%2);
    if (s.detail.probe) s.detail.probe->collect(s.next%2);
#endif
    flight.reading.reset();
    // One reference per slot, plus one per in-flight submission or displayed source.
    for (auto& slot:s.slots) if (slot && slot.use_count()==1) slot->release();
    if (!s.reader) return Pick::Empty;
    pickedAt=nowNs();
    bool retried=false;
    if (!s.waiting) {
        auto& signal=ImageSignal::shared();
        const bool allow=s.current && s.retryUs && cutoffNs>pickedAt;
        uint64_t generation=0;
        if (allow) { std::lock_guard guard(signal.lock); generation=signal.generation; }
        auto result=AImageReader_acquireLatestImageAsync(s.reader,&s.waiting,&s.fd);
        // Only a completely received video packet qualifies. Never wait for
        // network input, 45 Hz repeats, or a second attempt after the deadline.
        if (result==AMEDIA_IMGREADER_NO_BUFFER_AVAILABLE && allow && callback.decoding90Hz()) {
            const auto budget=s.retryUs;
            auto deadline=std::min(cutoffNs,pickedAt+int64_t(budget)*1000);
            std::unique_lock guard(signal.lock);
            auto left=deadline-nowNs();
            if (left>0) {
                signal.ready.wait_for(guard,std::chrono::nanoseconds(left),[&]{return generation!=signal.generation;});
                guard.unlock();
                retried=true;
                result=AImageReader_acquireLatestImageAsync(s.reader,&s.waiting,&s.fd);
            }
        }
        if (result==AMEDIA_IMGREADER_NO_BUFFER_AVAILABLE) return retried?Pick::RetryEmpty:Pick::Empty;
        require(result==AMEDIA_OK && s.waiting,"Decoder image acquisition failed");
    }
    if (s.fd>=0) {
        pollfd p{s.fd,POLLIN,0};
        int rc=poll(&p,1,0);
        if (!rc || (rc<0 && errno==EINTR)) return Pick::Waiting;
        require(rc>0 && (p.revents&POLLIN),"Decoder fence failed");
        ::close(std::exchange(s.fd,-1));
    }
    auto it=std::find_if(s.slots.begin(),s.slots.end(),[](auto& f){return !f || !f->image;});
    require(it!=s.slots.end(),"No free video frame slot");
    if (!*it) *it=std::make_shared<Frame>();
    Frame& f=**it;
    f.image=std::exchange(s.waiting,nullptr);
    AHardwareBuffer* ahb=nullptr;
    int64_t pts=0;
    AImageCropRect r{};
    CHECK(AImage_getHardwareBuffer(f.image,&ahb));
    CHECK(AImage_getTimestamp(f.image,&pts));
    CHECK(AImage_getCropRect(f.image,&r));
    AHardwareBuffer_Desc desc{};
    AHardwareBuffer_describe(ahb,&desc);
    require(r.right-r.left==s.video.width && r.bottom-r.top==s.video.height && r.left>=0 && r.top>=0 &&
            r.right<=int(desc.width) && r.bottom<=int(desc.height),"Unexpected decoder crop");
    f.crop={float(r.left)/desc.width,float(r.top)/desc.height,float(s.video.width)/desc.width,float(s.video.height)/desc.height};
    f.texture=s.import(ahb);
    callback.latch(pts/1000,f.meta);
    s.current=*it;
    return retried?Pick::RetryReady:Pick::Ready;
}

void Renderer::acquire() {
    CHECK(state->wide.acquire());
}

void Renderer::release() {
    auto detail=state->detail.release();
    auto wide=state->wide.release();
    checkResult(detail,"xrReleaseSwapchainImage(detail)");
    checkResult(wide,"xrReleaseSwapchainImage(wide)");
}

void Renderer::disableDetail() {
    // Already submitted images may still be in use. Retire at session teardown.
    state->dual=false;
}

uint32_t Renderer::draw(const XrView* views,XrCompositionLayerProjectionView (&projection)[2][2]) {
    auto& s=*state;
    auto& f=s.flights[s.next++%2];
    f.reading=s.current;
    auto* frame=f.reading.get();
    require(frame,"Missing decoder image");
    const auto layout=s.streamLayout;
    VkImageMemoryBarrier access{VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER};
    VkDescriptorImageInfo image{s.sampler,frame->texture->view,VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL};
    VkWriteDescriptorSet write{VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,nullptr,f.set,0,0,1,
                               VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,&image};
    vkUpdateDescriptorSets(s.device,1,&write,0,nullptr);
    access.image=frame->texture->image; access.subresourceRange=colorRange;
    access.srcQueueFamilyIndex=VK_QUEUE_FAMILY_FOREIGN_EXT; access.dstQueueFamilyIndex=s.family;
    access.oldLayout=VK_IMAGE_LAYOUT_GENERAL; access.newLayout=VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;
    access.dstAccessMask=VK_ACCESS_SHADER_READ_BIT;
    Push wide[2]{};
    XrFovf detail[2]{};
    bool dual=s.dual;
    for (unsigned i=0;i<2;++i) {
        wide[i]=project(frame->meta,views[i],i,s.video,frame->crop);
        if (dual && !detailFov(wide[i],detail[i])) dual=false;
    }
    if (dual) {
        const auto result=s.detail.acquire();
        if (XR_FAILED(result)) {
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
    vkCmdPipelineBarrier(f.cmd,VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT,VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT,
                         0,0,nullptr,0,nullptr,1,&access);
    vkCmdBindDescriptorSets(f.cmd,VK_PIPELINE_BIND_POINT_GRAPHICS,layout,0,1,&f.set,0,nullptr);
    // No intermediate full-eye texture. Both projections read the same
    // decoder image, with one ownership transfer, command buffer and fence.
    auto drawLayer=[&](Surface& surface,unsigned layer) {
        const auto size=surface.extent;
        VkViewport viewport{0,0,float(size.width),float(size.height),0,1};
        VkRect2D rect{{},size};
        vkCmdSetViewport(f.cmd,0,1,&viewport);
        vkCmdSetScissor(f.cmd,0,1,&rect);
        for (uint32_t i=0;i<2;i++) {
            auto& p=projection[layer][i];
            p.type=XR_TYPE_COMPOSITION_LAYER_PROJECTION_VIEW;
            p.pose=views[i].pose;
            p.fov=layer?detail[i]:views[i].fov;
            p.subImage={surface.swap,{{0,0},{int(size.width),int(size.height)}},i};
            auto data=wide[i];
            if (layer) {
                data.fov={tanf(p.fov.angleLeft),tanf(p.fov.angleRight),tanf(p.fov.angleUp),tanf(p.fov.angleDown)};
                data.settings.x=-1.f;
            }
            VkRenderPassBeginInfo ri{VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO};
            ri.renderPass=s.pass; ri.framebuffer=surface.targets.at(surface.acquired*2+i).fb;
            ri.renderArea=rect;
            vkCmdBeginRenderPass(f.cmd,&ri,VK_SUBPASS_CONTENTS_INLINE);
            vkCmdBindPipeline(f.cmd,VK_PIPELINE_BIND_POINT_GRAPHICS,s.stream);
            vkCmdPushConstants(f.cmd,layout,bothStages,0,sizeof(data),&data);
            vkCmdDraw(f.cmd,3,1,0,0);
            vkCmdEndRenderPass(f.cmd);
        }
    };
    drawLayer(s.wide,0);
    if (dual) drawLayer(s.detail,1);
    std::swap(access.srcQueueFamilyIndex,access.dstQueueFamilyIndex);
    std::swap(access.oldLayout,access.newLayout);
    std::swap(access.srcAccessMask,access.dstAccessMask);
    vkCmdPipelineBarrier(f.cmd,VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT,VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT,
                         0,0,nullptr,0,nullptr,1,&access);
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
    CHECK(vkEndCommandBuffer(f.cmd));
    VkSubmitInfo submit{VK_STRUCTURE_TYPE_SUBMIT_INFO};
    submit.commandBufferCount=1; submit.pCommandBuffers=&f.cmd;
    CHECK(vkResetFences(s.device,1,&f.fence));
    CHECK(vkQueueSubmit(s.queue,1,&submit,f.fence));
    return dual?2:1;
}
