#pragma once
#include "common.hpp"

// This standalone diagnostic deliberately serializes draws. No decoder, video
// resampling, or inter-frame resource ownership is involved in the measurement.
class Chart {
    friend class Sheet;
    struct Push {
        float left, right, up, down;
        int32_t kind, mode, frame;
    };
    VkDevice device{};
    VkFormat format{};
    VkQueue queue{};
    VkCommandPool pool{};
    VkCommandBuffer cmd{};
    VkRenderPass pass{};
    VkPipelineLayout layout{};
    VkPipeline pipe{};
    Chart()=default;

    void pipeline() {
        static constexpr uint32_t vertex[] =
#include "chart.vert.h"
        ;
        static constexpr uint32_t fragment[] =
#include "chart.frag.h"
        ;
        VkPushConstantRange range{VK_SHADER_STAGE_FRAGMENT_BIT,0,sizeof(Push)};
        VkPipelineLayoutCreateInfo li{VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
        li.pushConstantRangeCount=1; li.pPushConstantRanges=&range;
        CHECK(vkCreatePipelineLayout(device,&li,nullptr,&layout));
        VkPipelineShaderStageCreateInfo stages[2]{};
        for (int i=0;i<2;++i) {
            auto& stage=stages[i];
            stage.sType=VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO;
            stage.stage=i?VK_SHADER_STAGE_FRAGMENT_BIT:VK_SHADER_STAGE_VERTEX_BIT;
            stage.pName="main";
            VkShaderModuleCreateInfo si{VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO};
            si.codeSize=i?sizeof(fragment):sizeof(vertex);
            si.pCode=i?fragment:vertex;
            auto result=vkCreateShaderModule(device,&si,nullptr,&stage.module);
            if (result!=VK_SUCCESS && i) vkDestroyShaderModule(device,stages[0].module,nullptr);
            CHECK(result);
        }
        VkPipelineVertexInputStateCreateInfo vi{VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
        VkPipelineInputAssemblyStateCreateInfo ia{VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO};
        ia.topology=VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST;
        VkPipelineViewportStateCreateInfo vs{VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO};
        vs.viewportCount=vs.scissorCount=1;
        VkPipelineRasterizationStateCreateInfo rs{VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO};
        rs.lineWidth=1;
        VkPipelineMultisampleStateCreateInfo ms{VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO};
        ms.rasterizationSamples=VK_SAMPLE_COUNT_1_BIT;
        VkPipelineColorBlendAttachmentState a{};
        a.colorWriteMask=15;
        VkPipelineColorBlendStateCreateInfo blend{VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO};
        blend.attachmentCount=1; blend.pAttachments=&a;
        VkDynamicState dynamic[]={VK_DYNAMIC_STATE_VIEWPORT,VK_DYNAMIC_STATE_SCISSOR};
        VkPipelineDynamicStateCreateInfo ds{VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO};
        ds.dynamicStateCount=2; ds.pDynamicStates=dynamic;
        VkGraphicsPipelineCreateInfo pi{VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO};
        pi.stageCount=2; pi.pStages=stages; pi.pVertexInputState=&vi; pi.pInputAssemblyState=&ia;
        pi.pViewportState=&vs; pi.pRasterizationState=&rs; pi.pMultisampleState=&ms;
        pi.pColorBlendState=&blend; pi.pDynamicState=&ds; pi.layout=layout; pi.renderPass=pass;
        auto result=vkCreateGraphicsPipelines(device,VK_NULL_HANDLE,1,&pi,nullptr,&pipe);
        for (auto& stage:stages) vkDestroyShaderModule(device,stage.module,nullptr);
        CHECK(result);
    }
public:
    Chart(const Chart&)=delete;
    Chart& operator=(const Chart&)=delete;
    Chart(const XrGraphicsBindingVulkan2KHR& binding,VkFormat fmt):Chart() {
        device=binding.device;
        format=fmt;
        vkGetDeviceQueue(device,binding.queueFamilyIndex,binding.queueIndex,&queue);
        VkCommandPoolCreateInfo cp{VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
        cp.queueFamilyIndex=binding.queueFamilyIndex;
        CHECK(vkCreateCommandPool(device,&cp,nullptr,&pool));
        VkCommandBufferAllocateInfo ai{VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO};
        ai.commandPool=pool; ai.level=VK_COMMAND_BUFFER_LEVEL_PRIMARY; ai.commandBufferCount=1;
        CHECK(vkAllocateCommandBuffers(device,&ai,&cmd));
        VkAttachmentDescription target{};
        target.format=format; target.samples=VK_SAMPLE_COUNT_1_BIT;
        target.loadOp=target.stencilLoadOp=VK_ATTACHMENT_LOAD_OP_DONT_CARE;
        target.storeOp=VK_ATTACHMENT_STORE_OP_STORE;
        target.stencilStoreOp=VK_ATTACHMENT_STORE_OP_DONT_CARE;
        target.finalLayout=VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
        VkAttachmentReference ref{0,target.finalLayout};
        VkSubpassDescription sub{};
        sub.pipelineBindPoint=VK_PIPELINE_BIND_POINT_GRAPHICS;
        sub.colorAttachmentCount=1; sub.pColorAttachments=&ref;
        VkRenderPassCreateInfo rp{VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO};
        rp.attachmentCount=1; rp.pAttachments=&target; rp.subpassCount=1; rp.pSubpasses=&sub;
        CHECK(vkCreateRenderPass(device,&rp,nullptr,&pass));
        pipeline();
    }
    ~Chart() {
        vkDestroyCommandPool(device,pool,nullptr);
        vkDestroyPipeline(device,pipe,nullptr);
        vkDestroyPipelineLayout(device,layout,nullptr);
        vkDestroyRenderPass(device,pass,nullptr);
    }
};

class Sheet {
    Chart& c;
    VkExtent2D size{};
    struct Target { VkImageView view{}; VkFramebuffer fb{}; };
    std::vector<std::array<Target,2>> targets;
    explicit Sheet(Chart& chart):c(chart) {}
public:
    XrSwapchain swap{};
    Sheet(const Sheet&)=delete;
    Sheet& operator=(const Sheet&)=delete;
    Sheet(Chart& chart,XrSession session,int width,int height):Sheet(chart) {
        require(width>0 && height>0,"Invalid chart size");
        size={uint32_t(width),uint32_t(height)};
        XrSwapchainCreateInfo ci{XR_TYPE_SWAPCHAIN_CREATE_INFO};
        ci.usageFlags=XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT|XR_SWAPCHAIN_USAGE_SAMPLED_BIT;
        ci.format=c.format; ci.width=size.width; ci.height=size.height;
        ci.arraySize=2; ci.faceCount=ci.mipCount=ci.sampleCount=1;
        CHECK(xrCreateSwapchain(session,&ci,&swap));
        uint32_t count=0;
        CHECK(xrEnumerateSwapchainImages(swap,0,&count,nullptr));
        std::vector<XrSwapchainImageVulkan2KHR> images(count,{XR_TYPE_SWAPCHAIN_IMAGE_VULKAN2_KHR});
        CHECK(xrEnumerateSwapchainImages(swap,count,&count,
              reinterpret_cast<XrSwapchainImageBaseHeader*>(images.data())));
        targets.resize(count);
        for (uint32_t i=0;i<count;++i) for (uint32_t eye=0;eye<2;++eye) {
            auto& target=targets[i][eye];
            VkImageViewCreateInfo vi{VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO};
            vi.image=images[i].image; vi.viewType=VK_IMAGE_VIEW_TYPE_2D; vi.format=c.format;
            vi.subresourceRange={VK_IMAGE_ASPECT_COLOR_BIT,0,1,eye,1};
            CHECK(vkCreateImageView(c.device,&vi,nullptr,&target.view));
            VkFramebufferCreateInfo fi{VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO};
            fi.renderPass=c.pass; fi.attachmentCount=1; fi.pAttachments=&target.view;
            fi.width=size.width; fi.height=size.height; fi.layers=1;
            CHECK(vkCreateFramebuffer(c.device,&fi,nullptr,&target.fb));
        }
    }
    ~Sheet() {
        for (auto& image:targets) for (auto& target:image) {
            vkDestroyFramebuffer(c.device,target.fb,nullptr);
            vkDestroyImageView(c.device,target.view,nullptr);
        }
        if (swap) xrDestroySwapchain(swap);
    }
    void draw(const XrFovf* twoFovs,int kind,int modeId,int frameId) {
        uint32_t index;
        XrSwapchainImageAcquireInfo acquire{XR_TYPE_SWAPCHAIN_IMAGE_ACQUIRE_INFO};
        CHECK(xrAcquireSwapchainImage(swap,&acquire,&index));
        XrSwapchainImageWaitInfo wait{XR_TYPE_SWAPCHAIN_IMAGE_WAIT_INFO};
        wait.timeout=XR_INFINITE_DURATION;
        CHECK(xrWaitSwapchainImage(swap,&wait));
        CHECK(vkResetCommandPool(c.device,c.pool,0));
        VkCommandBufferBeginInfo begin{VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
        begin.flags=VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
        CHECK(vkBeginCommandBuffer(c.cmd,&begin));
        VkViewport viewport{0,0,float(size.width),float(size.height),0,1};
        VkRect2D rect{{},size};
        vkCmdBindPipeline(c.cmd,VK_PIPELINE_BIND_POINT_GRAPHICS,c.pipe);
        vkCmdSetViewport(c.cmd,0,1,&viewport);
        vkCmdSetScissor(c.cmd,0,1,&rect);
        for (int eye=0;eye<2;++eye) {
            VkRenderPassBeginInfo rp{VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO};
            rp.renderPass=c.pass; rp.framebuffer=targets[index][eye].fb; rp.renderArea=rect;
            vkCmdBeginRenderPass(c.cmd,&rp,VK_SUBPASS_CONTENTS_INLINE);
            const auto& f=twoFovs[eye];
            Chart::Push data{std::tan(f.angleLeft),std::tan(f.angleRight),std::tan(f.angleUp),
                             std::tan(f.angleDown),kind,modeId,frameId};
            vkCmdPushConstants(c.cmd,c.layout,VK_SHADER_STAGE_FRAGMENT_BIT,0,sizeof(data),&data);
            vkCmdDraw(c.cmd,3,1,0,0);
            vkCmdEndRenderPass(c.cmd);
        }
        CHECK(vkEndCommandBuffer(c.cmd));
        VkSubmitInfo submit{VK_STRUCTURE_TYPE_SUBMIT_INFO};
        submit.commandBufferCount=1; submit.pCommandBuffers=&c.cmd;
        CHECK(vkQueueSubmit(c.queue,1,&submit,VK_NULL_HANDLE));
        CHECK(vkQueueWaitIdle(c.queue));
        XrSwapchainImageReleaseInfo release{XR_TYPE_SWAPCHAIN_IMAGE_RELEASE_INFO};
        CHECK(xrReleaseSwapchainImage(swap,&release));
    }
};
