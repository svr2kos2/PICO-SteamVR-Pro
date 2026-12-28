#pragma once
#include "common.hpp"
#include <algorithm>
#include <utility>

// Debug sessions only. Read small patches from both layers after rendering,
// then inspect them once the matching normal frame fence has signalled.
class EyeProbe {
    static constexpr unsigned axis[]={10,25,50,75,90};
    static constexpr unsigned count=5,edge=8,pixels=edge*edge,tiles=count*count;
    static constexpr unsigned size=tiles*pixels*4*2;
    struct Slot {
        VkBuffer buffer{};
        VkDeviceMemory memory{};
        void* mapped{};
        size_t frame{};
    };
    Slot slots[2]{};
    VkDevice device;
    VkFormat format;
    const char* layer;
    std::vector<VkImage> images;
    std::array<VkBufferImageCopy,2*tiles> copies{};
public:
    EyeProbe(VkDevice d,VkFormat fmt,const char* name):device(d),format(fmt),layer(name) {}
    EyeProbe(const EyeProbe&)=delete;
    ~EyeProbe() {
        for (auto& slot:slots) {
            if (slot.mapped) vkUnmapMemory(device,slot.memory);
            vkDestroyBuffer(device,slot.buffer,nullptr);
            vkFreeMemory(device,slot.memory,nullptr);
        }
    }
    template<typename MemoryType>
    void init(const std::vector<XrSwapchainImageVulkan2KHR>& chain,VkExtent2D extent,MemoryType memoryType) {
        require(extent.width>=100 && extent.height>=100,"XR target too small to probe");
        for (const auto& entry:chain) images.push_back(entry.image);
        for (unsigned idx=0;idx<copies.size();++idx) {
            auto& copy=copies[idx];
            copy.bufferOffset=idx*pixels*4;
            copy.imageSubresource={VK_IMAGE_ASPECT_COLOR_BIT,0,idx/tiles,1};
            copy.imageOffset={int(extent.width*axis[idx%count]/100-edge/2),
                              int(extent.height*axis[(idx/count)%count]/100-edge/2),0};
            copy.imageExtent={edge,edge,1};
        }
        for (auto& slot:slots) {
            VkBufferCreateInfo bi{VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO};
            bi.size=size;
            bi.usage=VK_BUFFER_USAGE_TRANSFER_DST_BIT;
            CHECK(vkCreateBuffer(device,&bi,nullptr,&slot.buffer));
            VkMemoryRequirements req{};
            vkGetBufferMemoryRequirements(device,slot.buffer,&req);
            VkMemoryAllocateInfo mi{VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO};
            mi.allocationSize=req.size;
            mi.memoryTypeIndex=memoryType(req.memoryTypeBits,
                VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT|VK_MEMORY_PROPERTY_HOST_COHERENT_BIT);
            CHECK(vkAllocateMemory(device,&mi,nullptr,&slot.memory));
            CHECK(vkBindBufferMemory(device,slot.buffer,slot.memory,0));
            CHECK(vkMapMemory(device,slot.memory,0,size,0,&slot.mapped));
        }
        INFO("EYE_PROBE active grid=5x5 tile=8x8 period=90 format=%d",format);
    }

    void copy(VkCommandBuffer cmd,uint32_t image,size_t frame) {
        if (frame!=1 && frame%90) return;
        auto& slot=slots[(frame-1)%2];
        VkImageMemoryBarrier barrier{VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER};
        barrier.image=images[image];
        barrier.subresourceRange={VK_IMAGE_ASPECT_COLOR_BIT,0,1,0,2};
        barrier.srcQueueFamilyIndex=barrier.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;
        barrier.srcAccessMask=VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT;
        barrier.dstAccessMask=VK_ACCESS_TRANSFER_READ_BIT;
        barrier.oldLayout=VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
        barrier.newLayout=VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
        vkCmdPipelineBarrier(cmd,VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT,VK_PIPELINE_STAGE_TRANSFER_BIT,
                             0,0,nullptr,0,nullptr,1,&barrier);
        vkCmdCopyImageToBuffer(cmd,barrier.image,barrier.newLayout,slot.buffer,copies.size(),copies.data());
        std::swap(barrier.oldLayout,barrier.newLayout);
        barrier.srcAccessMask=VK_ACCESS_TRANSFER_READ_BIT;
        barrier.dstAccessMask=VK_ACCESS_COLOR_ATTACHMENT_READ_BIT|VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT;
        VkBufferMemoryBarrier host{VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER};
        host.srcQueueFamilyIndex=host.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;
        host.buffer=slot.buffer;
        host.size=VK_WHOLE_SIZE;
        host.srcAccessMask=VK_ACCESS_TRANSFER_WRITE_BIT;
        host.dstAccessMask=VK_ACCESS_HOST_READ_BIT;
        vkCmdPipelineBarrier(cmd,VK_PIPELINE_STAGE_TRANSFER_BIT,
                             VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT|VK_PIPELINE_STAGE_HOST_BIT,
                             0,0,nullptr,1,&host,1,&barrier);
        slot.frame=frame;
    }

    void collect(unsigned index) {
        auto& slot=slots[index];
        if (!slot.frame) return;
        auto* bytes=static_cast<const uint8_t*>(slot.mapped);
        const int red=(format==VK_FORMAT_B8G8R8A8_UNORM || format==VK_FORMAT_B8G8R8A8_SRGB)?2:0;
        const bool srgb=format==VK_FORMAT_R8G8B8A8_SRGB || format==VK_FORMAT_B8G8R8A8_SRGB;
        for (unsigned eye=0;eye<2;++eye) {
            unsigned rgb[tiles]{},luma=0,peak=0,lit=0,minAlpha=255,centerAlpha=0;
            for (auto& region:rgb) {
                unsigned r=0,g=0,b=0;
                for (unsigned n=0;n<pixels;++n,bytes+=4) {
                    r+=bytes[red]; g+=bytes[1]; b+=bytes[2-red];
                    const unsigned high=std::max({bytes[0],bytes[1],bytes[2]});
                    peak=std::max(peak,high);
                    lit+=high>4;
                    minAlpha=std::min(minAlpha,unsigned(bytes[3]));
                    if (&region==&rgb[12]) centerAlpha+=bytes[3];
                }
                luma+=54*r+183*g+19*b;
                region=((r/pixels)<<16)|((g/pixels)<<8)|(b/pixels);
            }
            // Raw stored codes, hexadecimal RRGGBB. Coordinate origin is upper left.
            INFO("EYE_PROBE frame=%zu eye=%c TL=%06X TR=%06X BL=%06X BR=%06X center=%06X "
                 "meanY=%.2f peak=%u lit=%u/%u layer=%s alphaMin=%u alphaCenter=%u encoding=%s",slot.frame,eye?'R':'L',
                 rgb[6],rgb[8],rgb[16],rgb[18],rgb[12],
                 double(luma)/(256*tiles*pixels),peak,lit,tiles*pixels,layer,minAlpha,centerAlpha/pixels,
                 srgb?"sRGB":"linear");
        }
        slot.frame=0;
    }
};
