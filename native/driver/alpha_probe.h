#pragma once
#include <d3d11.h>
#include <wrl/client.h>
#include <cstdio>
#include <cstdint>

namespace pvr {
// Diagnostic builds only. Sample the inverse coverage strip before encoding,
// never the colour viewport. One staging texture, no wait on a busy GPU.
class AlphaProbe {
    static constexpr unsigned rows=24, columns=48, samples=rows*columns;
    Microsoft::WRL::ComPtr<ID3D11Texture2D> staging;
    unsigned side=0, peak=0;
    uint64_t captured=0, next=0;
    bool pending=false;

    void describe(const D3D11_MAPPED_SUBRESOURCE& data,unsigned eye,char (&line)[320]) const {
        unsigned clear=0,opaque=0,total=0,low=peak,high=0,tiles[16]{};
        for (unsigned y=0;y<rows;++y) {
            auto row=reinterpret_cast<const uint32_t*>(static_cast<const uint8_t*>(data.pData)
                      +data.RowPitch*(eye*rows+y));
            for (unsigned x=0;x<columns;++x) {
                const auto a=peak-(row[(2*x+1)*side/(2*columns)] & peak);
                clear+=a*50<peak;
                opaque+=(peak-a)*50<peak;
                if (a<low) low=a;
                if (a>high) high=a;
                total+=a;
                tiles[4*(y*4/rows)+x*4/columns]+=a;
            }
        }
        // Each tile is mean protected alpha in percent, in packed eye order.
        char grid[80]{};
        for (unsigned i=0;i<16;++i)
            sprintf_s(grid+4*i,sizeof(grid)-4*i,"%03u%c",
                (tiles[i]*100+peak*samples/32)/(peak*samples/16),i%4==3?'/':',');
        grid[63]=0;
        sprintf_s(line,"psvrp_pro: AlphaProbe system tick=%llu eye=%c side=%u n=%u "
                  "clear=%u opaque=%u min=%u max=%u peak=%u mean=%.4f gridPct=%s",
                  captured,eye?'R':'L',side,samples,clear,opaque,low,high,peak,
                  double(total)/(samples*peak),grid);
    }
public:
    template<class Log>
    void tick(ID3D11DeviceContext* ctx,ID3D11Texture2D* left,ID3D11Texture2D* right,
              unsigned colorSide,bool systemCoverage,uint64_t now,Log log) {
        if (pending) {
            D3D11_MAPPED_SUBRESOURCE data{};
            const auto hr=ctx->Map(staging.Get(),0,D3D11_MAP_READ,D3D11_MAP_FLAG_DO_NOT_WAIT,&data);
            if (hr==DXGI_ERROR_WAS_STILL_DRAWING) return;
            pending=false;
            if (SUCCEEDED(hr)) {
                char lines[2][320];
                for (unsigned e=0;e<2;++e) describe(data,e,lines[e]);
                ctx->Unmap(staging.Get(),0);
                for (auto& line:lines) log(line);
            } else log("psvrp_pro: AlphaProbe readback failed");
        }
        if (!systemCoverage || now<next) return;
        next=now+1000;
        D3D11_TEXTURE2D_DESC d{};
        left->GetDesc(&d);
        const auto height=(colorSide+2)/3;
        if (!colorSide || colorSide>d.Width || colorSide+height>d.Height) return;
        const unsigned maxValue=d.Format==DXGI_FORMAT_R10G10B10A2_UNORM?1023:255;
        if (!staging || side!=colorSide || peak!=maxValue) {
            side=colorSide;
            peak=maxValue;
            d.Width=side;
            d.Height=2*rows;
            d.Usage=D3D11_USAGE_STAGING;
            d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
            d.BindFlags=d.MiscFlags=0;
            Microsoft::WRL::ComPtr<ID3D11Device> device;
            ctx->GetDevice(&device);
            if (FAILED(device->CreateTexture2D(&d,nullptr,staging.ReleaseAndGetAddressOf()))) {
                log("psvrp_pro: AlphaProbe staging failed");
                return;
            }
        }
        for (unsigned e=0;e<2;++e) for (unsigned y=0;y<rows;++y) {
            const auto sy=side+(2*y+1)*height/(2*rows);
            const D3D11_BOX box{0,sy,0,side,sy+1,1};
            ctx->CopySubresourceRegion(staging.Get(),0,0,e*rows+y,0,e?right:left,0,&box);
        }
        captured=now;
        pending=true;
    }
};
} // namespace pvr
