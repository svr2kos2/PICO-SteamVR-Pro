#pragma once

#include "vrs_gaze.h"
#include <d3d11.h>
#include <nvapi.h>
#include <wrl/client.h>
#include <vector>
#include <string>

namespace vrs {
inline void nv(NvAPI_Status status,const char* operation) {
    if (status==NVAPI_OK) return;
    NvAPI_ShortString message{};
    NvAPI_GetErrorMessage(status,message);
    throw std::runtime_error(std::string(operation)+" ("+std::to_string(int(status))+"): "+message);
}

struct Library {
    Library() { nv(NvAPI_Initialize(),"Initialize NVAPI"); }
    ~Library() { NvAPI_Unload(); }
};

// The Atlas mapping is separable. Keep X at full rate in the whole vertical
// band, and Y in the horizontal band. Include the encoder's 3.5% transition
// plus 1.5% margin for quantization and late gaze updates. Whole tiles only.
class Rates {
    static constexpr unsigned tw=NV_VARIABLE_PIXEL_SHADING_TILE_WIDTH;
    static constexpr unsigned th=NV_VARIABLE_PIXEL_SHADING_TILE_HEIGHT;
    static constexpr float guard=.05f;
    struct Map {
        Microsoft::WRL::ComPtr<ID3D11Texture2D> texture;
        Microsoft::WRL::ComPtr<ID3D11NvShadingRateResourceView> view;
        Gaze::Origin previous{-1,-1};
    } maps[2];
    unsigned width{},height{},cols{},rows{};
    std::vector<uint8_t> indices;

    static bool outside(unsigned tile,unsigned extent,float origin,unsigned pixels) {
        return (tile+1)*extent<=(origin-guard)*pixels || tile*extent>=(origin+.25f+guard)*pixels;
    }

public:
    void init(ID3D11Device* device,unsigned w,unsigned h) {
        NV_D3D1x_GRAPHICS_CAPS caps{};
        nv(NvAPI_D3D1x_GetGraphicsCapabilities(device,NV_D3D1x_GRAPHICS_CAPS_VER,&caps),"VRS capabilities");
        if (!caps.bVariablePixelRateShadingSupported) throw std::runtime_error("D3D11 VRS unavailable");
        width=w; height=h;
        cols=(width+tw-1)/tw; rows=(height+th-1)/th;
        indices.resize(size_t(cols)*rows);
        D3D11_TEXTURE2D_DESC d{};
        d.Width=cols; d.Height=rows;
        d.ArraySize=d.MipLevels=d.SampleDesc.Count=1;
        d.Format=DXGI_FORMAT_R8_UINT;
        d.BindFlags=D3D11_BIND_SHADER_RESOURCE;
        NV_D3D11_SHADING_RATE_RESOURCE_VIEW_DESC desc{};
        desc.version=NV_D3D11_SHADING_RATE_RESOURCE_VIEW_DESC_VER;
        desc.Format=d.Format;
        desc.ViewDimension=NV_SRRV_DIMENSION_TEXTURE2D;
        for (auto& map:maps) {
            if (FAILED(device->CreateTexture2D(&d,nullptr,&map.texture)))
                throw std::runtime_error("Create VRS rate image");
            nv(NvAPI_D3D11_CreateShadingRateResourceView(device,map.texture.Get(),&desc,&map.view),
               "Create VRS view");
        }
    }

    void update(ID3D11DeviceContext* ctx,unsigned eye,Gaze::Origin origin) {
        auto& map=maps[eye];
        if (origin.x==map.previous.x && origin.y==map.previous.y) return;
        for (unsigned y=0;y<rows;++y) {
            const unsigned vertical=outside(y,th,origin.y,height)?2:0;
            for (unsigned x=0;x<cols;++x)
                indices[y*cols+x]=uint8_t(vertical | unsigned(outside(x,tw,origin.x,width)));
        }
        ctx->UpdateSubresource(map.texture.Get(),0,nullptr,indices.data(),cols,0);
        map.previous=origin;
    }

    void enable(ID3D11DeviceContext* ctx) const {
        NV_D3D11_VIEWPORT_SHADING_RATE_DESC vp{};
        vp.enableVariablePixelShadingRate=true;
        std::fill_n(vp.shadingRateTable,NV_MAX_PIXEL_SHADING_RATES,NV_PIXEL_X1_PER_RASTER_PIXEL);
        vp.shadingRateTable[1]=NV_PIXEL_X1_PER_2X1_RASTER_PIXELS;
        vp.shadingRateTable[2]=NV_PIXEL_X1_PER_1X2_RASTER_PIXELS;
        vp.shadingRateTable[3]=NV_PIXEL_X1_PER_2X2_RASTER_PIXELS;
        NV_D3D11_VIEWPORTS_SHADING_RATE_DESC table{NV_D3D11_VIEWPORTS_SHADING_RATE_DESC_VER,1,&vp};
        nv(NvAPI_D3D11_RSSetViewportsPixelShadingRates(ctx,&table),"Set VRS table");
    }

    void bind(ID3D11DeviceContext* ctx,unsigned eye) const {
        nv(NvAPI_D3D11_RSSetShadingRateResourceView(ctx,maps[eye].view.Get()),"Bind VRS view");
    }

    void disable(ID3D11DeviceContext* ctx) const {
        nv(NvAPI_D3D11_RSSetShadingRateResourceView(ctx,nullptr),"Unbind VRS view");
        NV_D3D11_VIEWPORTS_SHADING_RATE_DESC table{NV_D3D11_VIEWPORTS_SHADING_RATE_DESC_VER,0,nullptr};
        nv(NvAPI_D3D11_RSSetViewportsPixelShadingRates(ctx,&table),"Disable VRS");
    }
};
} // namespace vrs
