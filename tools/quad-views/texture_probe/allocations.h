#pragma once
#include <windows.h>
#include <d3d11.h>
#include <wrl/client.h>
#include <cstdint>
#include <cwchar>
#include "dimensions.h"

namespace texture_probe {
// Only the probe build includes this header in the driver.
struct Set {
    uint32_t w,h,format,samples;
    uint64_t handles[3];
};
struct Allocations {
    LONG count;
    LUID adapter;
    Set sets[12];
};

inline void nameFor(wchar_t (&name)[96],DWORD server,DWORD app) {
    swprintf_s(name,L"Local\\PSVRP_TextureTest_%lu_%lu",server,app);
}

#ifdef PSVRP_TEXTURE_PROBE
// The application owns the mapping. Only report the test app's own texture
// sets. Do not expose other clients' handles or accept commands from the app.
inline void publish(uint32_t app,ID3D11Device* device,const D3D11_TEXTURE2D_DESC& d,
                    const uint64_t (&handles)[3]) {
    if (!(((d.Width==width[0] || d.Width==packedWidth) && d.Height==height[0]) ||
          (d.Width==width[2] && d.Height==height[2]))) return;
    wchar_t name[96];
    nameFor(name,GetCurrentProcessId(),app);
    HANDLE file=OpenFileMappingW(FILE_MAP_WRITE,FALSE,name);
    if (!file) return;
    auto* data=static_cast<Allocations*>(MapViewOfFile(file,FILE_MAP_WRITE,0,0,sizeof(Allocations)));
    if (data) {
        const LONG i=InterlockedCompareExchange(&data->count,0,0);
        Microsoft::WRL::ComPtr<IDXGIDevice> dx;
        Microsoft::WRL::ComPtr<IDXGIAdapter> gpu;
        DXGI_ADAPTER_DESC desc{};
        if (i>=0 && i<12 && SUCCEEDED(device->QueryInterface(IID_PPV_ARGS(&dx))) &&
            SUCCEEDED(dx->GetAdapter(&gpu)) && SUCCEEDED(gpu->GetDesc(&desc))) {
            if (!i) data->adapter=desc.AdapterLuid;
            data->sets[i]={d.Width,d.Height,UINT(d.Format),d.SampleDesc.Count,
                           {handles[0],handles[1],handles[2]}};
            InterlockedExchange(&data->count,i+1);
        }
        UnmapViewOfFile(data);
    }
    CloseHandle(file);
}
#endif
}
