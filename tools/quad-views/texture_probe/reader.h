#pragma once
#include "allocations.h"
#include <dxgi1_4.h>
#include <array>
#include <cstdio>
#include <stdexcept>
#include <vector>

namespace texture_probe {
using Microsoft::WRL::ComPtr;
using Pixels=std::array<uint32_t,4>;

// This device receives only driver-issued handles. No native image, command
// queue or GPU pointer passes from the OpenXR writer into the readback path.
class Reader {
    struct Image {
        ComPtr<ID3D11Texture2D> source,staging;
        D3D11_BOX region[4];
        unsigned samples;
        bool bgra;
    };
    HANDLE file{};
    Allocations* data{};
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;
    std::vector<Image> images;
    static void check(HRESULT hr,const char* where) {
        if (SUCCEEDED(hr)) return;
        std::fprintf(stderr,"%s HRESULT=0x%08lx\n",where,hr);
        throw std::runtime_error(where);
    }
    void connect() {
        ComPtr<IDXGIFactory4> factory;
        ComPtr<IDXGIAdapter> adapter;
        check(CreateDXGIFactory1(IID_PPV_ARGS(&factory)),"DXGI factory");
        check(factory->EnumAdapterByLuid(data->adapter,IID_PPV_ARGS(&adapter)),"DXGI adapter");
        check(D3D11CreateDevice(adapter.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,0,nullptr,0,
              D3D11_SDK_VERSION,&device,nullptr,&context),"Readback device");
    }
    void refresh() {
        LONG n=InterlockedCompareExchange(&data->count,0,0);
        if (n<0 || n>12) throw std::runtime_error("invalid set count");
        if (n && !device) connect();
        while (images.size()<size_t(n)*3) {
            const auto slot=images.size();
            const auto& set=data->sets[slot/3];
            if (slot%3==0) std::printf("set=%zu size=%ux%u dxgi=%u samples=%u\n",
                slot/3,set.w,set.h,set.format,set.samples);
            Image img{};
            check(device->OpenSharedResource(reinterpret_cast<HANDLE>(set.handles[slot%3]),
                  IID_PPV_ARGS(&img.source)),"Open driver allocation");
            D3D11_TEXTURE2D_DESC d{};
            img.source->GetDesc(&d);
            if (d.Width!=set.w || d.Height!=set.h || d.SampleDesc.Count!=1 || UINT(d.Format)!=set.format)
                throw std::runtime_error("inconsistent driver allocation");
            switch (d.Format) {
            case DXGI_FORMAT_R8G8B8A8_TYPELESS: case DXGI_FORMAT_R8G8B8A8_UNORM:
            case DXGI_FORMAT_R8G8B8A8_UNORM_SRGB: break;
            case DXGI_FORMAT_B8G8R8A8_TYPELESS: case DXGI_FORMAT_B8G8R8A8_UNORM:
            case DXGI_FORMAT_B8G8R8A8_UNORM_SRGB: img.bgra=true; break;
            default: throw std::runtime_error("unsupported readback format");
            }
            img.samples=d.Width==packedWidth?4:1;
            for (unsigned i=0;i<img.samples;i++) {
                UINT x=img.samples==4?left[i]+width[i]/2:d.Width/2;
                UINT y=img.samples==4?height[i]/2:d.Height/2;
                img.region[i]={x,y,0,x+1,y+1,1};
            }
            d.Width=img.samples;
            d.Height=1;
            d.BindFlags=d.MiscFlags=0;
            d.Usage=D3D11_USAGE_STAGING;
            d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
            check(device->CreateTexture2D(&d,nullptr,&img.staging),"staging pixel");
            images.push_back(std::move(img));
        }
    }
public:
    explicit Reader(DWORD server) {
        wchar_t name[96];
        nameFor(name,server,GetCurrentProcessId());
        file=CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,sizeof(Allocations),name);
        if (file && GetLastError()!=ERROR_ALREADY_EXISTS)
            data=static_cast<Allocations*>(MapViewOfFile(file,FILE_MAP_WRITE,0,0,sizeof(Allocations)));
        if (!data) {
            if (file) CloseHandle(file);
            throw std::runtime_error("test allocation mapping");
        }
    }
    ~Reader() {
        UnmapViewOfFile(data);
        CloseHandle(file);
    }
    std::vector<Pixels> sample() {
        refresh();
        std::vector<Pixels> result(images.size());
        for (const auto& i:images)
            for (unsigned j=0;j<i.samples;++j)
                context->CopySubresourceRegion(i.staging.Get(),0,j,0,0,i.source.Get(),0,&i.region[j]);
        for (size_t slot=0;slot<images.size();slot++) {
            const auto& i=images[slot];
            D3D11_MAPPED_SUBRESOURCE m{};
            check(context->Map(i.staging.Get(),0,D3D11_MAP_READ,0,&m),"map driver pixel");
            for (unsigned j=0;j<i.samples;++j) {
                const auto* p=static_cast<const uint8_t*>(m.pData)+4*j;
                result[slot][j]=uint32_t(p[3])<<24 | p[i.bgra?2:0]<<16 | p[1]<<8 | p[i.bgra?0:2];
            }
            context->Unmap(i.staging.Get(),0);
        }
        return result;
    }
};
}
