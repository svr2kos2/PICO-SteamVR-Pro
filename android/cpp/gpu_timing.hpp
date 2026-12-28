#pragma once
#include "common.hpp"
#include <memory>
#include <new>
#include <utility>

// Optional trace on the renderer thread. Each flight owns two queries.
// The caller collects after its existing flight fence and clears after idle.
class GpuTiming {
    struct Sample {
        int64_t tag{};
        bool ended{};
    };
    std::array<Sample,2> samples{};
    VkDevice device{};
    VkQueryPool pool{};
    uint64_t mask{};
    double period{},wrapNs{};
    bool warned{};

    void warnOnce(const char* reason,int result=0) noexcept {
        if (!warned) WARN("GPU timing ignored: %s (result=%d)",reason,result);
        warned=true;
    }

public:
    GpuTiming()=default;
    GpuTiming(const GpuTiming&)=delete;
    GpuTiming& operator=(const GpuTiming&)=delete;
    ~GpuTiming() { clear(); }

    void init(VkPhysicalDevice physical,VkDevice logical,uint32_t family) noexcept {
        if (pool) return;
        if (!physical || !logical) return warnOnce("missing device");
        uint32_t count=0;
        vkGetPhysicalDeviceQueueFamilyProperties(physical,&count,nullptr);
        if (family>=count) return warnOnce("invalid queue family");
        std::unique_ptr<VkQueueFamilyProperties[]> queues(new(std::nothrow) VkQueueFamilyProperties[count]);
        if (!queues) return warnOnce("queue properties allocation failed");
        vkGetPhysicalDeviceQueueFamilyProperties(physical,&count,queues.get());
        if (family>=count) return warnOnce("missing queue family");
        const uint32_t bits=queues[family].timestampValidBits;
        if (!bits || bits>64) return warnOnce("queue timestamps unsupported");
        VkPhysicalDeviceProperties properties{};
        vkGetPhysicalDeviceProperties(physical,&properties);
        period=properties.limits.timestampPeriod;
        if (!std::isfinite(period) || period<=0) return warnOnce("invalid timestamp period");
        mask=~uint64_t{0}>>(64-bits);
        wrapNs=std::ldexp(period,int(bits));

        VkQueryPoolCreateInfo info{};
        info.sType=VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO;
        info.queryType=VK_QUERY_TYPE_TIMESTAMP;
        info.queryCount=uint32_t(samples.size()*2);
        VkQueryPool created{};
        const auto result=vkCreateQueryPool(logical,&info,nullptr,&created);
        if (result!=VK_SUCCESS) return warnOnce("vkCreateQueryPool",result);
        device=logical;
        pool=created;
        INFO("GPU timing enabled bits=%u periodNs=%.6f",bits,period);
    }

    // Record outside render passes, after vkBeginCommandBuffer and before vkEndCommandBuffer.
    void begin(VkCommandBuffer cmd,unsigned slot,int64_t tag) noexcept {
        if (!pool || slot>=samples.size()) return;
        samples[slot]={};
        if (!cmd || tag<=0) return;
        vkCmdResetQueryPool(cmd,pool,2*slot,2);
        vkCmdWriteTimestamp(cmd,VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT,pool,2*slot);
        samples[slot].tag=tag;
    }

    void end(VkCommandBuffer cmd,unsigned slot) noexcept {
        if (!pool || !cmd || slot>=samples.size()) return;
        auto& sample=samples[slot];
        if (!sample.tag || sample.ended) return;
        vkCmdWriteTimestamp(cmd,VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT,pool,2*slot+1);
        sample.ended=true;
    }

    int64_t collect(unsigned slot,int64_t& tag) noexcept {
        tag=0;
        if (!pool || slot>=samples.size()) return 0;
        const auto sample=std::exchange(samples[slot],Sample{});
        if (!sample.ended) return 0;
        uint64_t ticks[2]{};
        const auto result=vkGetQueryPoolResults(device,pool,2*slot,2,sizeof(ticks),ticks,
                                                sizeof(ticks[0]),VK_QUERY_RESULT_64_BIT);
        if (result!=VK_SUCCESS) {
            warnOnce("vkGetQueryPoolResults",result);
            return 0;
        }
        // Subtract modulo the queue's valid width, including the 64-bit case.
        // The CPU interval bounds duration, without assuming shared clock origins.
        const double ns=double((ticks[1]-ticks[0])&mask)*period;
        const int64_t elapsed=nowNs()-sample.tag;
        if (elapsed<=0 || double(elapsed)>=wrapNs || !std::isfinite(ns) ||
            ns<0.5 || ns>=0x1p63 || ns>double(elapsed)+period) {
            warnOnce("invalid or ambiguous timestamp interval");
            return 0;
        }
        tag=sample.tag;
        return std::llround(ns);
    }

    void clear() noexcept {
        if (pool) vkDestroyQueryPool(device,pool,nullptr);
        pool=VK_NULL_HANDLE;
        device=VK_NULL_HANDLE;
        samples={};
        warned=false;
    }
};
