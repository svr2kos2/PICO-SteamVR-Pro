#pragma once
#define XR_USE_PLATFORM_ANDROID
#define XR_USE_GRAPHICS_API_VULKAN
#define XR_USE_TIMESPEC
#define VK_USE_PLATFORM_ANDROID_KHR
#include <jni.h>
#include <android/log.h>
#include <android/hardware_buffer.h>
#include <time.h>
#include <vulkan/vulkan.h>
#include <openxr/openxr.h>
#include <openxr/openxr_platform.h>
#include <array>
#include <cmath>
#include <cstring>
#include <stdexcept>
#include <string>
#include <vector>

#define INFO(...) __android_log_print(ANDROID_LOG_INFO,"PVS",__VA_ARGS__)
#define WARN(...) __android_log_print(ANDROID_LOG_WARN,"PVS",__VA_ARGS__)
inline int64_t nowNs() {
    timespec t{};
    clock_gettime(CLOCK_MONOTONIC,&t);
    return t.tv_sec*1000000000LL+t.tv_nsec;
}
inline void require(bool ok, const char* why) {
    if (!ok) throw std::runtime_error(why);
}
inline void checkResult(int code, const char* op) {
    if (code < 0) throw std::runtime_error(std::string(op)+" failed: "+std::to_string(code));
}
#define CHECK(expr) checkResult((expr), #expr)
template<class T> T proc(XrInstance instance, const char* name) {
    PFN_xrVoidFunction ptr{};
    CHECK(xrGetInstanceProcAddr(instance,name,&ptr));
    require(ptr!=nullptr,name);
    return reinterpret_cast<T>(ptr);
}
#define XR_PROC(instance,name) proc<PFN_##name>(instance,#name)
inline bool valid(XrSpaceLocationFlags flags) {
    constexpr auto both=XR_SPACE_LOCATION_POSITION_VALID_BIT | XR_SPACE_LOCATION_ORIENTATION_VALID_BIT;
    return (flags & both)==both;
}
constexpr XrPosef identity{{0,0,0,1},{0,0,0}};
constexpr auto stereo = XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO;
