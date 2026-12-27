#ifdef NDEBUG
#undef NDEBUG
#endif
#define XR_USE_GRAPHICS_API_VULKAN
#include "vk_extensions.h"
#include <cassert>
#include <cstdio>

namespace {
using namespace psvrp_quad;
constexpr auto memory="VK_KHR_external_memory_win32";
constexpr auto semaphore="VK_KHR_external_semaphore_win32";
const char* required="";
unsigned calls{};

XrResult XRAPI_CALL query(XrInstance,XrSystemId id,uint32_t cap,uint32_t* count,char* names) {
    ++calls;
    if(!id)return XR_ERROR_SYSTEM_INVALID;
    *count=static_cast<uint32_t>(std::strlen(required)+1);
    if(!cap)return XR_SUCCESS;
    if(id==2)return XR_ERROR_RUNTIME_FAILURE;
    assert(cap>=*count);
    std::memcpy(names,required,*count);
    return XR_SUCCESS;
}

void queryTests() {
    uint32_t n{};
    assert(deviceExtensions(query,{},1,0,&n,nullptr)==XR_SUCCESS);
    assert(calls==2 && n==std::strlen(memory)+std::strlen(semaphore)+2);
    required="  VK_EXT_game  VK_EXT_game VK_KHR_external_memory_win32_more VK_KHR_external_semaphore_win32 ";
    constexpr char expected[]="VK_EXT_game VK_KHR_external_memory_win32_more VK_KHR_external_semaphore_win32 VK_KHR_external_memory_win32";
    assert(deviceExtensions(query,{},1,0,&n,nullptr)==XR_SUCCESS && n==sizeof(expected));
    char buffer[sizeof(expected)+1];
    std::memset(buffer,'!',sizeof(buffer));
    assert(deviceExtensions(query,{},1,n-1,&n,buffer)==XR_ERROR_SIZE_INSUFFICIENT);
    assert(n==sizeof(expected) && buffer[0]=='!');
    assert(deviceExtensions(query,{},1,n,&n,buffer)==XR_SUCCESS);
    assert(n==sizeof(expected) && !std::memcmp(buffer,expected,n) && buffer[n]=='!');
    assert(deviceExtensions(query,{},0,0,&n,nullptr)==XR_ERROR_SYSTEM_INVALID);
    assert(deviceExtensions(query,{},2,0,&n,nullptr)==XR_ERROR_RUNTIME_FAILURE);
    assert(deviceExtensions(query,{},1,1,&n,nullptr)==XR_ERROR_VALIDATION_FAILURE);
}

const XrVulkanDeviceCreateInfoKHR* original{};
VkResult outcome=VK_SUCCESS;
XrResult xrStatus=XR_SUCCESS;

XrResult XRAPI_CALL create(XrInstance,const XrVulkanDeviceCreateInfoKHR* info,VkDevice*,VkResult* result) {
    if(++calls==2) {
        assert(info==original);
        *result=VK_SUCCESS;
        return XR_SUCCESS;
    }
    assert(calls==1 && info!=original && info->next==original->next);
    const auto* vk=info->vulkanCreateInfo;
    const auto* app=original->vulkanCreateInfo;
    assert(vk!=app && vk->pNext==app->pNext && vk->pEnabledFeatures==app->pEnabledFeatures);
    assert(vk->enabledExtensionCount==3);
    assert(!std::strcmp(vk->ppEnabledExtensionNames[0],"VK_EXT_game"));
    assert(!std::strcmp(vk->ppEnabledExtensionNames[1],memory));
    assert(!std::strcmp(vk->ppEnabledExtensionNames[2],semaphore));
    *result=outcome;
    return xrStatus;
}

void createTests() {
    const char* names[]={"VK_EXT_game",memory,memory,semaphore};
    VkDeviceCreateInfo vk{VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO};
    vk.ppEnabledExtensionNames=names;
    vk.enabledExtensionCount=3;
    XrVulkanDeviceCreateInfoKHR xr{XR_TYPE_VULKAN_DEVICE_CREATE_INFO_KHR};
    xr.vulkanCreateInfo=&vk;
    original=&xr;
    VkDevice device{};
    VkResult result{};
    bool timeline=true;
    auto run=[&] {
        calls=0;
        assert(createVkDevice(create,{},&xr,&device,&result,timeline)==xrStatus);
        assert(xr.vulkanCreateInfo==&vk && vk.ppEnabledExtensionNames==names);
    };
    run();
    assert(!timeline && calls==1 && vk.enabledExtensionCount==3);
    VkPhysicalDeviceVulkan12Features core{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES};
    VkPhysicalDeviceFeatures2 first{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,&core};
    vk.pNext=&first;
    run();
    assert(!timeline && !core.timelineSemaphore);
    core.timelineSemaphore=VK_TRUE;
    run();
    assert(timeline && vk.pNext==&first && first.pNext==&core);
    VkPhysicalDeviceTimelineSemaphoreFeatures ext{VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_TIMELINE_SEMAPHORE_FEATURES};
    ext.timelineSemaphore=VK_TRUE;
    first.pNext=&ext;
    run();
    assert(timeline && first.pNext==&ext);
    outcome=VK_ERROR_EXTENSION_NOT_PRESENT;
    run();
    assert(!timeline && calls==2 && result==VK_SUCCESS);
    xrStatus=XR_ERROR_RUNTIME_FAILURE;
    run();
    assert(!timeline && calls==1);
    xrStatus=XR_SUCCESS;
    vk.enabledExtensionCount=4; // both extensions already requested by game
    run();
    assert(!timeline && calls==1 && result==outcome);
    vk.enabledExtensionCount=1;
    outcome=VK_ERROR_OUT_OF_DEVICE_MEMORY;
    run();
    assert(!timeline && calls==1 && result==outcome);
}
}

int main() {
    queryTests();
    createTests();
    std::puts("Vulkan extension negotiation tests passed");
}
