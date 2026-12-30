// Self-contained OpenXR 1.0 application. The layer, not this process, obtains
// gaze and decides where the inset should be. No PSVRP headers or IPC required.
#include <windows.h>
#include <d3d11.h>
#include <d3dcompiler.h>
#include <wrl/client.h>
#define XR_USE_GRAPHICS_API_D3D11
#define XR_NO_PROTOTYPES
#include <openxr/openxr.h>
#include <openxr/openxr_platform.h>
#include "probe_projection.h"
#include <algorithm>
#include <bit>
#include <cmath>
#include <cwchar>
#include <cstdio>
#include <cstring>
#include <stdexcept>
#include <vector>

#pragma comment(lib,"dxgi.lib")
#pragma comment(lib,"d3d11.lib")
#pragma comment(lib,"d3dcompiler.lib")

namespace {
using Microsoft::WRL::ComPtr;
constexpr auto quad=XR_VIEW_CONFIGURATION_TYPE_PRIMARY_QUAD_VARJO;
constexpr auto format=DXGI_FORMAT_R8G8B8A8_UNORM_SRGB;
constexpr const char* layer="XR_APILAYER_PSVRP_quad_views";

void require(bool valid,const char* what) {
    if (!valid) throw std::runtime_error(what);
}
void check(XrResult result,const char* what) {
    if (XR_FAILED(result) || result==XR_TIMEOUT_EXPIRED) {
        std::fprintf(stderr,"OpenXR result %d at %s\n",int(result),what);
        throw std::runtime_error(what);
    }
}
void graphics(HRESULT hr,const char* what) {
    if (FAILED(hr)) {
        std::fprintf(stderr,"HRESULT %08lx at %s\n",static_cast<unsigned long>(hr),what);
        throw std::runtime_error(what);
    }
}

struct Images {
    XrSwapchain chain{};
    uint32_t width{},height{};
    std::vector<ComPtr<ID3D11RenderTargetView>> targets;
};

// The frame code in each view permits a decoder to tell a spatial alignment
// error apart from a stale swapchain image. The two context copies are placed
// far enough apart that at most one can be covered by the inset.
constexpr char shader[]=R"hlsl(
cbuffer Params : register(b0) {
    float2 invSize;
    uint view;
    uint frame;
    float4 tangents;
    float2 origin;
};
float4 vs(uint id : SV_VertexID) : SV_Position {
    float2 corner = float2((id << 1) & 2, id & 2);
    return float4(corner * float2(2,-2) + float2(-1,1),0,1);
}
float4 ps(float4 pos : SV_Position) : SV_Target {
    float2 local = pos.xy - origin;
    float2 uv = local * invSize;
    bool detail = view >= 2;
    float2 ray = lerp(tangents.xy, tangents.zw, uv);
    float2 cell = ray * 5;
    float2 edge = abs(frac(cell + .5) - .5);
    float2 grid = 1 - smoothstep(0, fwidth(cell)*1.5, edge);
    float radius = length(edge);
    float ring = 1 - smoothstep(0, fwidth(radius)*1.8, abs(radius-.31));
    float3 col = float3(.004,.014,.055)
        + float3(.012,.072,.17) * max(grid.x,grid.y)
        + float3(.04,.49,.83) * ring;
    if (detail) {
        float2 d = abs(uv - .5);
        // Alternating 1, 2 and 4 pixel-wide stripes in the insets.
        uint period = d.y < .10 ? 1 : (d.y < .23 ? 2 : 4);
        uint x = (uint)(uv.x < .5 ? local.x : local.y);
        if (max(d.x,d.y)<.405 && max(d.x,d.y)>.155)
            col = lerp(col, float3(.8,.93,1), ((x/period)&1) ? .85 : .03);
        if (max(d.x,d.y)<.075)
            col = view==2 ? float3(1,0,0) : float3(0,1,0);
    }
    bool code = detail ? abs(uv.y-.72)<.04 : abs(abs(uv.y-.5)-.41)<.03;
    if (code && uv.x>=.25 && uv.x<.75) {
        uint k = (uint)((uv.x-.25)*16);
        col = (float)((frame >> k)&1);
    }
    return float4(col,1);
}
)hlsl";
struct Pattern {
    ComPtr<ID3D11VertexShader> vs;
    ComPtr<ID3D11PixelShader> ps;
    ComPtr<ID3D11Buffer> constants;
    struct Params {
        float invWidth,invHeight;
        uint32_t view,frame;
        float left,up,right,down;
        float originX,originY,pad[2];
    };
    explicit Pattern(ID3D11Device* device) {
        auto compile=[](const char* entry,const char* target) {
            ComPtr<ID3DBlob> code,errors;
            auto hr=D3DCompile(shader,sizeof(shader)-1,"quad-pattern",nullptr,nullptr,entry,target,
                               D3DCOMPILE_OPTIMIZATION_LEVEL3,0,&code,&errors);
            if (errors) std::fwrite(errors->GetBufferPointer(),1,errors->GetBufferSize(),stderr);
            graphics(hr,"D3DCompile");
            return code;
        };
        auto vertex=compile("vs","vs_5_0"),pixel=compile("ps","ps_5_0");
        graphics(device->CreateVertexShader(vertex->GetBufferPointer(),vertex->GetBufferSize(),nullptr,&vs),"VS");
        graphics(device->CreatePixelShader(pixel->GetBufferPointer(),pixel->GetBufferSize(),nullptr,&ps),"PS");
        D3D11_BUFFER_DESC desc{};
        desc.ByteWidth=sizeof(Params);
        desc.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
        graphics(device->CreateBuffer(&desc,nullptr,&constants),"constants");
    }
    void draw(ID3D11DeviceContext* dc,const Images& image,uint32_t index,const XrRect2Di& rect,uint32_t i,
              uint32_t frame,const XrFovf& fov) {
        D3D11_VIEWPORT viewport{float(rect.offset.x),float(rect.offset.y),
                                float(rect.extent.width),float(rect.extent.height),0,1};
        Params p{1.f/viewport.Width,1.f/viewport.Height,i,frame,std::tan(fov.angleLeft),std::tan(fov.angleUp),
                 std::tan(fov.angleRight),std::tan(fov.angleDown),viewport.TopLeftX,viewport.TopLeftY,{}};
        dc->UpdateSubresource(constants.Get(),0,nullptr,&p,0,0);
        dc->RSSetViewports(1,&viewport);
        dc->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        dc->VSSetShader(vs.Get(),nullptr,0);
        dc->PSSetShader(ps.Get(),nullptr,0);
        dc->PSSetConstantBuffers(0,1,constants.GetAddressOf());
        dc->OMSetRenderTargets(1,image.targets.at(index).GetAddressOf(),nullptr);
        dc->Draw(3,0);
        dc->OMSetRenderTargets(0,nullptr,nullptr);
    }
};

struct Device {
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> dc;
    explicit Device(const XrGraphicsRequirementsD3D11KHR& requirements) {
        ComPtr<IDXGIFactory1> factory;
        graphics(CreateDXGIFactory1(IID_PPV_ARGS(&factory)),"DXGI factory");
        for (UINT i=0;;++i) {
            ComPtr<IDXGIAdapter1> adapter;
            graphics(factory->EnumAdapters1(i,&adapter),"XR adapter");
            DXGI_ADAPTER_DESC1 desc{};
            graphics(adapter->GetDesc1(&desc),"DXGI adapter");
            if (std::memcmp(&desc.AdapterLuid,&requirements.adapterLuid,sizeof(LUID))) continue;
            graphics(D3D11CreateDevice(adapter.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,0,nullptr,0,
                                       D3D11_SDK_VERSION,&device,nullptr,&dc),"D3D11 device");
            require(device->GetFeatureLevel()>=requirements.minFeatureLevel,"D3D11 feature level");
            return;
        }
    }
};
} // namespace

int wmain(int argc,wchar_t** argv) try {
    bool headset=false,packed=false,toggle=false,submittedFov=false,validArgs=argc>=2;
    for (int i=2;i<argc;++i) {
        if (!headset && !std::wcscmp(argv[i],L"--headset")) headset=true;
        else if (!packed && !std::wcscmp(argv[i],L"--packed")) packed=true;
        else if (!toggle && !std::wcscmp(argv[i],L"--toggle")) toggle=true;
        else if (!submittedFov && !std::wcscmp(argv[i],L"--submitted-fov")) submittedFov=true;
        else validArgs=false;
    }
    if (!validArgs) {
        std::fprintf(stderr,"Usage: probe.exe <absolute-path-to-openxr_loader.dll> [--headset] [--packed] [--toggle] [--submitted-fov]\n");
        return 2;
    }
    HMODULE loader=LoadLibraryExW(argv[1],nullptr,LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR|LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    require(loader!=nullptr,"loading OpenXR loader");
    auto xrGetInstanceProcAddr=std::bit_cast<PFN_xrGetInstanceProcAddr>(GetProcAddress(loader,"xrGetInstanceProcAddr"));
    require(xrGetInstanceProcAddr!=nullptr,"xrGetInstanceProcAddr");
    XrInstance instance=XR_NULL_HANDLE;
    auto proc=[&](const char* name) {
        PFN_xrVoidFunction fn{};
        check(xrGetInstanceProcAddr(instance,name,&fn),name);
        require(fn!=nullptr,name);
        return fn;
    };
#define XR_FN(name) auto name=std::bit_cast<PFN_##name>(proc(#name))
    XR_FN(xrEnumerateInstanceExtensionProperties);
    XR_FN(xrCreateInstance);
    const char* extensions[]={XR_KHR_D3D11_ENABLE_EXTENSION_NAME,XR_VARJO_QUAD_VIEWS_EXTENSION_NAME,
                              XR_VARJO_FOVEATED_RENDERING_EXTENSION_NAME};
    bool found[3]{};
    for (const char* provider:{static_cast<const char*>(nullptr),layer}) {
        if (provider && found[0] && found[1] && found[2]) break;
        uint32_t count{};
        auto result=xrEnumerateInstanceExtensionProperties(provider,0,&count,nullptr);
        if (provider && XR_FAILED(result)) break;
        check(result,"extension count");
        std::vector<XrExtensionProperties> ext(count,{XR_TYPE_EXTENSION_PROPERTIES});
        check(xrEnumerateInstanceExtensionProperties(provider,count,&count,ext.data()),"extensions");
        for (auto& e:ext) for (unsigned i=0;i<3;++i)
            if (!std::strcmp(extensions[i],e.extensionName)) found[i]=true;
    }
    for (unsigned i=0;i<3;++i)
        std::printf("extension=%s enumerated=%u\n",extensions[i],unsigned(found[i]));
    // Explicit layers can add extensions even when the loader only lists the
    // runtime's global set. The instance must actually accept all three.
    XrInstanceCreateInfo ci{XR_TYPE_INSTANCE_CREATE_INFO};
    strcpy_s(ci.applicationInfo.applicationName,"PSVRP Quad Views Probe");
    ci.applicationInfo.apiVersion=XR_MAKE_VERSION(1,0,0);
    ci.enabledExtensionCount=3;
    ci.enabledExtensionNames=extensions;
    check(xrCreateInstance(&ci,&instance),"xrCreateInstance");
    XR_FN(xrDestroyInstance);
    XR_FN(xrGetSystem);
    XR_FN(xrGetSystemProperties);
    XR_FN(xrEnumerateViewConfigurations);
    XR_FN(xrEnumerateViewConfigurationViews);
    XR_FN(xrGetD3D11GraphicsRequirementsKHR);
    XR_FN(xrCreateSession);
    XR_FN(xrEnumerateReferenceSpaces);
    XR_FN(xrGetReferenceSpaceBoundsRect);
    XR_FN(xrCreateReferenceSpace);
    XR_FN(xrLocateSpace);
    XR_FN(xrEnumerateSwapchainFormats);
    XR_FN(xrCreateSwapchain);
    XR_FN(xrEnumerateSwapchainImages);
    XR_FN(xrAcquireSwapchainImage);
    XR_FN(xrWaitSwapchainImage);
    XR_FN(xrReleaseSwapchainImage);
    XR_FN(xrPollEvent);
    XR_FN(xrBeginSession);
    XR_FN(xrWaitFrame);
    XR_FN(xrBeginFrame);
    XR_FN(xrLocateViews);
    XR_FN(xrEndFrame);
    XR_FN(xrDestroySwapchain);
    XR_FN(xrDestroySpace);
    XR_FN(xrDestroySession);
#undef XR_FN
    XrSystemGetInfo info{XR_TYPE_SYSTEM_GET_INFO,nullptr,XR_FORM_FACTOR_HEAD_MOUNTED_DISPLAY};
    XrSystemId sys{};
    check(xrGetSystem(instance,&info,&sys),"xrGetSystem");
    XrSystemFoveatedRenderingPropertiesVARJO features{XR_TYPE_SYSTEM_FOVEATED_RENDERING_PROPERTIES_VARJO};
    XrSystemProperties system{XR_TYPE_SYSTEM_PROPERTIES,&features};
    check(xrGetSystemProperties(instance,sys,&system),"xrGetSystemProperties");
    std::printf("system=%s foveated=%u\n",system.systemName,features.supportsFoveatedRendering);
    require(features.supportsFoveatedRendering==XR_TRUE,"no dynamic foveation");
    uint32_t count{};
    check(xrEnumerateViewConfigurations(instance,sys,0,&count,nullptr),"config count");
    std::vector<XrViewConfigurationType> configs(count);
    check(xrEnumerateViewConfigurations(instance,sys,count,&count,configs.data()),"configs");
    require(std::find(configs.begin(),configs.end(),quad)!=configs.end(),"missing primary quad configuration");
    check(xrEnumerateViewConfigurationViews(instance,sys,quad,0,&count,nullptr),"view count");
    require(count==4,"expected four views");
    XrFoveatedViewConfigurationViewVARJO active[4]{};
    XrViewConfigurationView desc[4]{};
    for (unsigned i=0;i<4;++i) {
        active[i]={XR_TYPE_FOVEATED_VIEW_CONFIGURATION_VIEW_VARJO,nullptr,XR_TRUE};
        desc[i]={XR_TYPE_VIEW_CONFIGURATION_VIEW,&active[i]};
    }
    check(xrEnumerateViewConfigurationViews(instance,sys,quad,4,&count,desc),"view recommendations");
    require(count==4,"inconsistent view count");
    XrGraphicsRequirementsD3D11KHR req{XR_TYPE_GRAPHICS_REQUIREMENTS_D3D11_KHR};
    check(xrGetD3D11GraphicsRequirementsKHR(instance,sys,&req),"D3D11 graphics requirements");
    Device gpu(req);
    Pattern pattern(gpu.device.Get());
    XrGraphicsBindingD3D11KHR binding{XR_TYPE_GRAPHICS_BINDING_D3D11_KHR,nullptr,gpu.device.Get()};
    XrSessionCreateInfo sessionInfo{XR_TYPE_SESSION_CREATE_INFO,&binding,0,sys};
    XrSession session{};
    check(xrCreateSession(instance,&sessionInfo,&session),"xrCreateSession");
    XrReferenceSpaceCreateInfo ref{XR_TYPE_REFERENCE_SPACE_CREATE_INFO};
    ref.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_LOCAL;
    ref.poseInReferenceSpace.orientation.w=1;
    XrSpace space{};
    check(xrCreateReferenceSpace(session,&ref,&space),"local space");
    check(xrEnumerateReferenceSpaces(session,0,&count,nullptr),"space count");
    require(count>1,"missing reference spaces");
    std::vector<XrReferenceSpaceType> spaces(count);
    uint32_t needed=0;
    require(xrEnumerateReferenceSpaces(session,count-1,&needed,spaces.data())==XR_ERROR_SIZE_INSUFFICIENT &&
            needed==count,"reference space capacity handling");
    check(xrEnumerateReferenceSpaces(session,count,&count,spaces.data()),"space types");
    ref.referenceSpaceType=XR_REFERENCE_SPACE_TYPE_COMBINED_EYE_VARJO;
    require(std::count(spaces.begin(),spaces.end(),ref.referenceSpaceType)==1,"combined eye enumeration");
    XrExtent2Df bounds{1,1};
    require(xrGetReferenceSpaceBoundsRect(session,ref.referenceSpaceType,&bounds)==XR_SPACE_BOUNDS_UNAVAILABLE &&
            !bounds.width && !bounds.height,"unexpected combined eye bounds");
    XrSpace eye{};
    check(xrCreateReferenceSpace(session,&ref,&eye),"combined eye space");
    check(xrEnumerateSwapchainFormats(session,0,&count,nullptr),"format count");
    std::vector<int64_t> formats(count);
    check(xrEnumerateSwapchainFormats(session,count,&count,formats.data()),"formats");
    require(std::find(formats.begin(),formats.end(),int64_t(format))!=formats.end(),"missing RGBA8 sRGB");
    // Packed mode uses a single top-aligned row: context L/R, inset L/R.
    // A view still has its own projection and imageRect within that swapchain.
    std::vector<Images> images(packed?1:4);
    XrRect2Di rects[4]{};
    for (unsigned i=0;i<4;++i) {
        auto& img=images[packed?0:i];
        auto width=desc[i].recommendedImageRectWidth;
        auto height=desc[i].recommendedImageRectHeight;
        require(width && height && width<=desc[i].maxImageRectWidth &&
                height<=desc[i].maxImageRectHeight,"invalid recommendation");
        require(width<=D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION-img.width &&
                height<=D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION,"swapchain exceeds D3D11 texture limits");
        std::printf("view=%u size=%ux%u offset=%u,0\n",i,width,height,img.width);
        rects[i]={{int32_t(img.width),0},{int32_t(width),int32_t(height)}};
        img.width+=width;
        img.height=(std::max)(img.height,height);
    }
    if (packed) std::printf("packed=%ux%u\n",images[0].width,images[0].height);
    for (auto& img:images) {
        XrSwapchainCreateInfo sc{XR_TYPE_SWAPCHAIN_CREATE_INFO};
        sc.usageFlags=XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT|XR_SWAPCHAIN_USAGE_SAMPLED_BIT;
        sc.format=format;
        sc.sampleCount=sc.faceCount=sc.arraySize=sc.mipCount=1;
        sc.width=img.width;
        sc.height=img.height;
        check(xrCreateSwapchain(session,&sc,&img.chain),"xrCreateSwapchain");
        check(xrEnumerateSwapchainImages(img.chain,0,&count,nullptr),"image count");
        require(count!=0,"empty swapchain");
        std::vector<XrSwapchainImageD3D11KHR> handles(count,{XR_TYPE_SWAPCHAIN_IMAGE_D3D11_KHR});
        check(xrEnumerateSwapchainImages(img.chain,count,&count,reinterpret_cast<XrSwapchainImageBaseHeader*>(handles.data())),"images");
        for (auto& item:handles) {
            D3D11_RENDER_TARGET_VIEW_DESC rtv{};
            rtv.Format=format;
            rtv.ViewDimension=D3D11_RTV_DIMENSION_TEXTURE2D;
            ComPtr<ID3D11RenderTargetView> target;
            graphics(gpu.device->CreateRenderTargetView(item.texture,&rtv,&target),"swapchain RTV");
            img.targets.push_back(target);
        }
    }
    std::fflush(stdout);
    unsigned submitted=0,frames=0,changes=0,tracked=0;
    XrFovf previous{};
    bool running=false,done=false;
    const auto start=GetTickCount64();
    while (!done && submitted<(headset?2700u:260u) && GetTickCount64()-start<(headset?33000u:5000u)) {
        XrEventDataBuffer event{XR_TYPE_EVENT_DATA_BUFFER};
        while (xrPollEvent(instance,&event)==XR_SUCCESS) {
            if (event.type==XR_TYPE_EVENT_DATA_SESSION_STATE_CHANGED) {
                auto state=reinterpret_cast<XrEventDataSessionStateChanged*>(&event)->state;
                if (state==XR_SESSION_STATE_READY) {
                    XrSessionBeginInfo begin{XR_TYPE_SESSION_BEGIN_INFO,nullptr,quad};
                    check(xrBeginSession(session,&begin),"quad xrBeginSession");
                    running=true;
                } else if (state>=XR_SESSION_STATE_STOPPING) done=true;
            }
            event={XR_TYPE_EVENT_DATA_BUFFER};
        }
        if (done) break;
        if (!running) { Sleep(5); continue; }
        XrFrameState state{XR_TYPE_FRAME_STATE};
        check(xrWaitFrame(session,nullptr,&state),"xrWaitFrame");
        check(xrBeginFrame(session,nullptr),"xrBeginFrame");
        ++frames;
        XrFrameEndInfo end{XR_TYPE_FRAME_END_INFO,nullptr,state.predictedDisplayTime,XR_ENVIRONMENT_BLEND_MODE_OPAQUE};
        XrCompositionLayerProjectionView views[4]{};
        XrCompositionLayerProjection projection{XR_TYPE_COMPOSITION_LAYER_PROJECTION};
        const auto* header=reinterpret_cast<const XrCompositionLayerBaseHeader*>(&projection);
        if (state.shouldRender) {
            XrSpaceVelocity velocity{XR_TYPE_SPACE_VELOCITY};
            XrSpaceLocation gaze{XR_TYPE_SPACE_LOCATION,&velocity};
            check(xrLocateSpace(eye,space,state.predictedDisplayTime,&gaze),"locate combined eye");
            require(!velocity.velocityFlags,"unexpected eye velocity");
            const bool available=(gaze.locationFlags&XR_SPACE_LOCATION_ORIENTATION_TRACKED_BIT)!=0;
            if(available){
                require(gaze.locationFlags&XR_SPACE_LOCATION_ORIENTATION_VALID_BIT,"invalid tracked eye");
                ++tracked;
            }
            // Keep EYE1 and the combined eye active while the application
            // deliberately requests a fixed frustum for part of the run.
            const bool fixed=toggle && submitted>=130 && submitted<190;
            XrViewLocateFoveatedRenderingVARJO dynamic{XR_TYPE_VIEW_LOCATE_FOVEATED_RENDERING_VARJO,nullptr,
                                                       XrBool32(available && !fixed)};
            XrViewLocateInfo locate{XR_TYPE_VIEW_LOCATE_INFO,&dynamic,quad,state.predictedDisplayTime,space};
            XrViewState valid{XR_TYPE_VIEW_STATE};
            XrView poses[4]{};
            for (auto& v:poses) v.type=XR_TYPE_VIEW;
            check(xrLocateViews(session,&locate,&valid,4,&count,poses),"quad xrLocateViews");
            require(count==4,"expected four located views");
            if (valid.viewStateFlags & XR_VIEW_STATE_ORIENTATION_VALID_BIT) {
                // Emulate a second locate for late pose updates. Both render
                // projections must stay fixed for this predicted display time.
                if (packed && !headset && submitted%20==0) {
                    Sleep(3);
                    XrView late[4]{};
                    for (auto& v:late) v.type=XR_TYPE_VIEW;
                    XrViewState lateState{XR_TYPE_VIEW_STATE};
                    check(xrLocateViews(session,&locate,&lateState,4,&count,late),"repeat xrLocateViews");
                    require(count==4,"expected four late views");
                    for (unsigned i=2;i<4;i++)
                        require(!std::memcmp(&poses[i].fov,&late[i].fov,sizeof(XrFovf)),
                                "inset changed within one frame");
                }
                if(submittedFov)resizeProbeInsets(poses);
                uint32_t idx[4]{};
                for (unsigned k=0;k<images.size();++k) {
                    auto& image=images[k];
                    uint32_t selected{};
                    XrSwapchainImageWaitInfo wait{XR_TYPE_SWAPCHAIN_IMAGE_WAIT_INFO,nullptr,1'500'000'000};
                    check(xrAcquireSwapchainImage(image.chain,nullptr,&selected),"acquire");
                    check(xrWaitSwapchainImage(image.chain,&wait),"wait image");
                    if (packed) {
                        constexpr float black[]={0,0,0,1};
                        gpu.dc->ClearRenderTargetView(image.targets.at(selected).Get(),black);
                    }
                    for (unsigned i=k;i<(packed?4:k+1);++i) {
                        const auto& f=poses[i].fov;
                        require(f.angleLeft<f.angleRight && f.angleDown<f.angleUp,"invalid FOV");
                        idx[i]=selected;
                        pattern.draw(gpu.dc.Get(),image,selected,rects[i],i,submitted+1,f);
                        views[i]={XR_TYPE_COMPOSITION_LAYER_PROJECTION_VIEW};
                        views[i].pose=poses[i].pose;
                        views[i].fov=f;
                        views[i].subImage={image.chain,rects[i],0};
                    }
                    check(xrReleaseSwapchainImage(image.chain,nullptr),"release");
                }
                const auto& f=poses[2].fov;
                if (submitted && (std::abs(previous.angleLeft-f.angleLeft)>1e-5f ||
                                  std::abs(previous.angleUp-f.angleUp)>1e-5f)) ++changes;
                previous=f;
                std::printf("frame=%u images=%u,%u,%u,%u inset=%.5f,%.5f\n",submitted+1,idx[0],idx[1],idx[2],idx[3],f.angleLeft,f.angleUp);
                projection.space=space;
                projection.viewCount=4;
                projection.views=views;
                end.layerCount=1;
                end.layers=&header;
            }
        }
        check(xrEndFrame(session,&end),"quad xrEndFrame");
        submitted+=end.layerCount;
    }
    std::printf("frames=%u quad_submitted=%u inset_changes=%u\n",frames,submitted,changes);
    std::printf("combined_eye_tracked=%u\n",tracked);
    for (auto& img:images) {
        img.targets.clear();
        check(xrDestroySwapchain(img.chain),"destroy swapchain");
    }
    check(xrDestroySpace(eye),"destroy combined eye");
    check(xrDestroySpace(space),"destroy space");
    check(xrDestroySession(session),"destroy session");
    check(xrDestroyInstance(instance),"destroy instance");
    require(submitted>0,"no quad projection submitted");
    return 0;
} catch (const std::exception& e) {
    std::fprintf(stderr,"Quad probe failed: %s\n",e.what());
    return 1;
}
