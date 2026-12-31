cmake_minimum_required(VERSION 3.22)
project(psvrp_headset LANGUAGES CXX)

# The archive cache survives a Gradle clean. Extract only the needed headers
# and the arm64 loader into the current variant's native build directory.
set(cache "${CMAKE_CURRENT_SOURCE_DIR}/.xr-sdk")
set(sdk "${CMAKE_CURRENT_BINARY_DIR}/sdk")
file(MAKE_DIRECTORY "${cache}")
function(import_sdk archive digest url entry)
    set(path "${cache}/${archive}")
    if(PSVRP_OFFLINE AND NOT EXISTS "${path}")
        message(FATAL_ERROR "Missing ${path}. Build once without -Offline to download the OpenXR SDKs.")
    endif()
    if(NOT EXISTS "${path}")
        file(DOWNLOAD "${url}" "${path}.download" EXPECTED_HASH "SHA256=${digest}"
             TLS_VERIFY ON TIMEOUT 180)
        file(RENAME "${path}.download" "${path}")
    endif()
    file(SHA256 "${path}" actual)
    if(NOT actual STREQUAL digest)
        message(FATAL_ERROR "OpenXR archive checksum mismatch: ${archive}")
    endif()
    file(ARCHIVE_EXTRACT INPUT "${path}" DESTINATION "${sdk}" PATTERNS "${entry}")
endfunction()

import_sdk(openxr_loader_for_android-1.1.53.aar
    8495a9cb5f792d53effbee25825557227dee2192f15455fbd2214037d0d3b97c
    "https://repo.maven.apache.org/maven2/org/khronos/openxr/openxr_loader_for_android/1.1.53/openxr_loader_for_android-1.1.53.aar"
    "prefab/modules/headers/include/openxr/*.h")
set(loader "OpenXR_Native_SDK/OpenXR/pico/loader/lib/${ANDROID_ABI}/libopenxr_loader.so")
import_sdk(pico-3.0.0.zip
    544126e1cac5cdbb877a37c6f319799ed4ef61dfc424b825e5af9e9626e5b1f0
    "https://sdk.picovr.com/developer-platform/sdk/PICO%20OpenXR%20SDK%203.0.0-20250422.zip"
    "${loader}")
add_library(openxr_loader SHARED IMPORTED)
set_target_properties(openxr_loader PROPERTIES IMPORTED_LOCATION "${sdk}/${loader}")

add_library(psvrp_headset SHARED cpp/client.cpp cpp/renderer.cpp cpp/anchor_preview.cpp cpp/preview_scene.cpp)
target_compile_definitions(psvrp_headset PRIVATE $<$<CONFIG:Debug>:PSVRP_DEBUG_READBACK>)
target_compile_features(psvrp_headset PRIVATE cxx_std_20)
target_compile_options(psvrp_headset PRIVATE -Wall -Wextra -Werror -Wno-missing-field-initializers
    "-ffile-prefix-map=${CMAKE_CURRENT_SOURCE_DIR}=/android")
target_link_options(psvrp_headset PRIVATE -Wl,-z,max-page-size=16384)
target_include_directories(psvrp_headset PRIVATE "${sdk}/prefab/modules/headers/include"
    "${CMAKE_CURRENT_BINARY_DIR}" "${CMAKE_CURRENT_SOURCE_DIR}/../native/include")
target_link_libraries(psvrp_headset PRIVATE openxr_loader vulkan EGL GLESv3 mediandk android log dl)

find_program(GLSLC glslc PATHS "${ANDROID_NDK}/shader-tools/${ANDROID_HOST_TAG}"
    "${ANDROID_NDK}/shader-tools/windows-x86_64" "${ANDROID_NDK}/shader-tools/linux-x86_64"
    "${ANDROID_NDK}/shader-tools/darwin-x86_64" REQUIRED)
function(compile_shader shader output)
    set(src "${CMAKE_CURRENT_SOURCE_DIR}/shaders/${shader}")
    set(out "${CMAKE_CURRENT_BINARY_DIR}/${output}.h")
    add_custom_command(OUTPUT "${out}"
        COMMAND "${GLSLC}" --target-env=vulkan1.1 -O -mfmt=c ${ARGN} "${src}" -o "${out}"
        DEPENDS "${src}" VERBATIM)
    target_sources(psvrp_headset PRIVATE "${out}")
endfunction()
compile_shader(stream.vert stream.vert)
# Keep the baseline module free of FragmentShadingRateKHR capabilities.
compile_shader(stream.vert stream.vrs.vert -DPSVRP_PERIPHERAL_VRS)
compile_shader(stream.frag stream.frag)
compile_shader(stream.frag stream.opaque.frag -DPSVRP_OPAQUE)
