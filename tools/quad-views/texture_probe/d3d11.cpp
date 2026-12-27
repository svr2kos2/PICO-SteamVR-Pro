#define XR_USE_GRAPHICS_API_D3D11
#include "backend.h"
#include "dimensions.h"
#include <d3d11_1.h>
#include <dxgi1_4.h>
#include <openxr/openxr_platform.h>
#include <wrl/client.h>
#include <algorithm>
#include <array>
#include <bit>
#include <cmath>
#include <stdexcept>
#include <unordered_map>

namespace texture_probe {
namespace {
using Microsoft::WRL::ComPtr;
void check(HRESULT result,const char* what) {
    if (FAILED(result)) throw std::runtime_error(what);
}

class D3D11 final : public Backend {
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;
    ComPtr<ID3D11DeviceContext1> rectContext;
    ComPtr<ID3D11Query> complete;
    XrGraphicsBindingD3D11KHR graphics{XR_TYPE_GRAPHICS_BINDING_D3D11_KHR};
    struct Chain {
        bool srgb;
        std::vector<ComPtr<ID3D11RenderTargetView>> targets;
    };
    std::unordered_map<XrSwapchain,Chain> chains;
public:
    D3D11(XrInstance instance,XrSystemId system,PFN_xrGetInstanceProcAddr get) {
        PFN_xrVoidFunction proc{};
        XrGraphicsRequirementsD3D11KHR req{XR_TYPE_GRAPHICS_REQUIREMENTS_D3D11_KHR};
        if (XR_FAILED(get(instance,"xrGetD3D11GraphicsRequirementsKHR",&proc)) || !proc ||
            XR_FAILED(std::bit_cast<PFN_xrGetD3D11GraphicsRequirementsKHR>(proc)(instance,system,&req)))
            throw std::runtime_error("D3D11 OpenXR requirements");
        ComPtr<IDXGIFactory4> factory;
        ComPtr<IDXGIAdapter> adapter;
        check(CreateDXGIFactory1(IID_PPV_ARGS(&factory)),"DXGI factory");
        check(factory->EnumAdapterByLuid(req.adapterLuid,IID_PPV_ARGS(&adapter)),"D3D11 XR adapter");
        check(D3D11CreateDevice(adapter.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,0,nullptr,0,
                                D3D11_SDK_VERSION,&device,nullptr,&context),"D3D11 device");
        if (device->GetFeatureLevel()<req.minFeatureLevel) throw std::runtime_error("D3D11 feature level");
        graphics.device=device.Get();
        D3D11_QUERY_DESC event{D3D11_QUERY_EVENT,0};
        check(device->CreateQuery(&event,&complete),"D3D11 completion query");
    }
    const void* binding() const override { return &graphics; }
    int64_t format(const std::vector<int64_t>& available,bool) const override {
        for (auto f:{DXGI_FORMAT_R8G8B8A8_UNORM,DXGI_FORMAT_R8G8B8A8_UNORM_SRGB})
            if (std::find(available.begin(),available.end(),f)!=available.end()) return f;
        throw std::runtime_error("D3D11 missing RGBA8");
    }
    void enumerate(XrSwapchain chain,PFN_xrEnumerateSwapchainImages list,uint32_t w,
                   uint32_t h,int64_t fmt) override {
        uint32_t n{};
        if (XR_FAILED(list(chain,0,&n,nullptr)) || !n) throw std::runtime_error("D3D11 image count");
        std::vector<XrSwapchainImageD3D11KHR> images(n,{XR_TYPE_SWAPCHAIN_IMAGE_D3D11_KHR});
        if (XR_FAILED(list(chain,n,&n,reinterpret_cast<XrSwapchainImageBaseHeader*>(images.data()))))
            throw std::runtime_error("D3D11 swapchain images");
        Chain data{fmt==DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,{}};
        D3D11_RENDER_TARGET_VIEW_DESC rtv{};
        rtv.ViewDimension=D3D11_RTV_DIMENSION_TEXTURE2D;
        rtv.Format=DXGI_FORMAT(fmt);
        for (const auto& image:images) {
            D3D11_TEXTURE2D_DESC desc{};
            image.texture->GetDesc(&desc);
            if (desc.Width!=w || desc.Height!=h) throw std::runtime_error("D3D11 image dimensions");
            ComPtr<ID3D11RenderTargetView> view;
            check(device->CreateRenderTargetView(image.texture,&rtv,&view),"D3D11 render target");
            data.targets.push_back(std::move(view));
        }
        chains.insert_or_assign(chain,std::move(data));
    }
    void paint(XrSwapchain chain,uint32_t index,uint32_t rgb) override {
        const auto& data=chains.at(chain);
        context->ClearRenderTargetView(data.targets.at(index).Get(),color(rgb,data.srgb).data());
        wait();
    }
    void paintPacked(XrSwapchain chain,uint32_t index,const uint32_t (&rgb)[4]) override {
        if (!rectContext) {
            D3D11_FEATURE_DATA_D3D11_OPTIONS options{};
            check(device->CheckFeatureSupport(D3D11_FEATURE_D3D11_OPTIONS,&options,sizeof(options)),
                  "D3D11 feature options");
            if (!options.ClearView) throw std::runtime_error("D3D11 ClearView unavailable");
            check(context.As(&rectContext),"D3D11.1 context");
        }
        const auto& data=chains.at(chain);
        auto* view=data.targets.at(index).Get();
        constexpr float black[]{0,0,0,1};
        context->ClearRenderTargetView(view,black);
        for (unsigned i=0;i<4;++i) {
            const D3D11_RECT rect{LONG(left[i]),0,LONG(left[i]+width[i]),LONG(height[i])};
            rectContext->ClearView(view,color(rgb[i],data.srgb).data(),&rect,1);
        }
        wait();
    }
private:
    static std::array<float,4> color(uint32_t rgb,bool srgb) {
        auto channel=[srgb](uint32_t v) {
            const float c=float(v&255)/255.f;
            if (!srgb) return c;
            return c<=.04045f ? c/12.92f : std::pow((c+.055f)/1.055f,2.4f);
        };
        return {channel(rgb>>16),channel(rgb>>8),channel(rgb),1.f};
    }
    void wait() {
        context->End(complete.Get());
        context->Flush();
        const auto deadline=GetTickCount64()+2000;
        HRESULT hr;
        while ((hr=context->GetData(complete.Get(),nullptr,0,D3D11_ASYNC_GETDATA_DONOTFLUSH))==S_FALSE) {
            if (GetTickCount64()>=deadline) throw std::runtime_error("D3D11 GPU timeout");
            SwitchToThread();
        }
        check(hr,"D3D11 GPU query");
    }
};
} // namespace

std::unique_ptr<Backend> makeD3D11(XrInstance instance,XrSystemId system,PFN_xrGetInstanceProcAddr get) {
    return std::make_unique<D3D11>(instance,system,get);
}
} // namespace texture_probe
