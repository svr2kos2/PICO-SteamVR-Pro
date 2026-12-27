#pragma once
#include <vulkan/vulkan.h>
#include <openxr/openxr.h>
#include <openxr/openxr_platform.h>
#include <cstring>
#include <string>
#include <vector>

namespace psvrp_quad {
namespace vk_extensions {
inline bool append(std::vector<const char*>& names,const char* name) {
    for(auto* existing:names)if(std::strcmp(existing,name)==0)return false;
    names.push_back(name);
    return true;
}

inline bool addInterop(std::vector<const char*>& names) {
    const bool memory=append(names,"VK_KHR_external_memory_win32");
    const bool semaphore=append(names,"VK_KHR_external_semaphore_win32");
    return memory || semaphore;
}

// Device support alone does not mean the game enabled this feature.
inline bool hasTimeline(const void* head) noexcept {
    for(auto* p=static_cast<const VkBaseInStructure*>(head);p;p=p->pNext) {
        if(p->sType==VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES)
            return reinterpret_cast<const VkPhysicalDeviceVulkan12Features*>(p)->timelineSemaphore==VK_TRUE;
        if(p->sType==VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_TIMELINE_SEMAPHORE_FEATURES)
            return reinterpret_cast<const VkPhysicalDeviceTimelineSemaphoreFeatures*>(p)->timelineSemaphore==VK_TRUE;
    }
    return false;
}
}

inline XrResult deviceExtensions(PFN_xrGetVulkanDeviceExtensionsKHR next,XrInstance instance,
                                 XrSystemId system,uint32_t cap,uint32_t* count,char* names) noexcept try {
    if(!next)return XR_ERROR_FUNCTION_UNSUPPORTED;
    if(!count || (cap && !names))return XR_ERROR_VALIDATION_FAILURE;
    uint32_t size{};
    auto status=next(instance,system,0,&size,nullptr);
    if(XR_FAILED(status))return status;
    std::string raw(size?size:1,'\0');
    status=next(instance,system,static_cast<uint32_t>(raw.size()),&size,raw.data());
    if(XR_FAILED(status))return status;
    if(size>raw.size() || (size && raw[size-1]!='\0'))return XR_ERROR_RUNTIME_FAILURE;

    // Tokenize our private copy. Keep the runtime's order, matching whole
    // extension names even when one name is a prefix of another.
    std::vector<const char*> tokens;
    char* p=raw.data();
    while(*p) {
        if(*p==' ') { ++p; continue; }
        auto* start=p;
        while(*p && *p!=' ')++p;
        if(*p)*p++='\0';
        vk_extensions::append(tokens,start);
    }
    vk_extensions::addInterop(tokens);
    std::string merged;
    for(auto* token:tokens) {
        if(!merged.empty())merged+=' ';
        merged+=token;
    }
    if(merged.size()>=UINT32_MAX)return XR_ERROR_OUT_OF_MEMORY;
    *count=static_cast<uint32_t>(merged.size()+1);
    if(!cap)return XR_SUCCESS;
    if(cap<*count)return XR_ERROR_SIZE_INSUFFICIENT;
    std::memcpy(names,merged.c_str(),*count);
    return XR_SUCCESS;
} catch(...) { return XR_ERROR_OUT_OF_MEMORY; }

inline XrResult createVkDevice(PFN_xrCreateVulkanDeviceKHR next,XrInstance instance,
                               const XrVulkanDeviceCreateInfoKHR* info,VkDevice* device,
                               VkResult* result,bool& timeline) noexcept {
    timeline=false;
    if(!next)return XR_ERROR_FUNCTION_UNSUPPORTED;
    if(!info || !info->vulkanCreateInfo || !device || !result ||
       info->type!=XR_TYPE_VULKAN_DEVICE_CREATE_INFO_KHR ||
       info->vulkanCreateInfo->sType!=VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO)
        return XR_ERROR_VALIDATION_FAILURE;
    auto xr=*info;
    auto vk=*info->vulkanCreateInfo;
    if(vk.enabledExtensionCount && !vk.ppEnabledExtensionNames)return XR_ERROR_VALIDATION_FAILURE;
    std::vector<const char*> names;
    bool added{};
    try {
        for(uint32_t i=0;i<vk.enabledExtensionCount;++i) {
            const auto* name=vk.ppEnabledExtensionNames[i];
            if(!name)return XR_ERROR_VALIDATION_FAILURE;
            vk_extensions::append(names,name);
        }
        added=vk_extensions::addInterop(names);
    } catch(...) {
        return next(instance,info,device,result);
    }
    vk.enabledExtensionCount=static_cast<uint32_t>(names.size());
    vk.ppEnabledExtensionNames=names.data();
    xr.vulkanCreateInfo=&vk;
    const auto status=next(instance,&xr,device,result);
    if(XR_FAILED(status))return status;
    // Only retry a rejected optional addition. Never retry after a successful
    // device creation, an XR error, or a failure unrelated to these features.
    if(added && (*result==VK_ERROR_EXTENSION_NOT_PRESENT || *result==VK_ERROR_FEATURE_NOT_PRESENT))
        return next(instance,info,device,result);
    if(*result==VK_SUCCESS)timeline=vk_extensions::hasTimeline(vk.pNext);
    return status;
}
}
