// Standalone AMF hardware test. No SteamVR, headset, desktop capture or
// cross-adapter copies. Feed synthetic DX11 RGBA textures to the real backend.
#include "amf_encoder.h"
#include <d3d10.h>
#include <d3d11_1.h>
#include <dxgi1_2.h>
#include <wrl/client.h>
#include <filesystem>
#include <fstream>
#include <memory>
#include <stdexcept>
#include <vector>

namespace {
using Microsoft::WRL::ComPtr;
using Clock=std::chrono::steady_clock;
namespace fs=std::filesystem;

void check(HRESULT hr) { if (FAILED(hr)) throw hr; }

struct Device {
    ComPtr<ID3D11Device> gpu;
    ComPtr<ID3D11DeviceContext1> context;
    Device() {
        ComPtr<IDXGIFactory1> factory;
        check(CreateDXGIFactory1(IID_PPV_ARGS(&factory)));
        for (UINT i=0;;++i) {
            ComPtr<IDXGIAdapter1> adapter;
            const auto hr=factory->EnumAdapters1(i,&adapter);
            if (hr==DXGI_ERROR_NOT_FOUND) throw std::runtime_error("No AMD hardware adapter found");
            check(hr);
            DXGI_ADAPTER_DESC1 info{};
            check(adapter->GetDesc1(&info));
            if (info.VendorId!=0x1002 || (info.Flags&DXGI_ADAPTER_FLAG_SOFTWARE)) continue;
            std::printf("DXGI adapter %u: %ls, vendor=%04x device=%04x LUID=%016llx\n",
                        i,info.Description,info.VendorId,info.DeviceId,std::bit_cast<uint64_t>(info.AdapterLuid));
            ComPtr<ID3D11DeviceContext> immediate;
            check(D3D11CreateDevice(adapter.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                                    nullptr,0,D3D11_SDK_VERSION,&gpu,nullptr,&immediate));
            check(immediate.As(&context));
            ComPtr<ID3D10Multithread> protection;
            check(gpu.As(&protection));
            protection->SetMultithreadProtected(TRUE);
            break;
        }
    }
};

bool key(std::span<const uint8_t> data) {
    unsigned sets=0;
    for (size_t i=0;i+5<data.size();++i) {
        if (data[i] || data[i+1] || data[i+2]!=1) continue;
        const auto kind=data[i+3]>>1;
        if (kind>=32 && kind<=34) sets|=1u<<(kind-32);
        if (kind<32) return (kind==19 || kind==20) && sets==7;
    }
    throw std::runtime_error("No HEVC slice");
}

void exercise(Device& device,const fs::path& folder,unsigned count,unsigned width,unsigned height) {
    const auto name="amf-"+std::to_string(width)+"x"+std::to_string(height)+".h265";
    std::ofstream file;
    file.exceptions(std::ios::badbit|std::ios::failbit);
    file.open(folder/name,std::ios::binary);
    D3D11_TEXTURE2D_DESC desc{};
    desc.Width=width; desc.Height=height;
    desc.Format=DXGI_FORMAT_R8G8B8A8_UNORM;
    desc.MipLevels=desc.ArraySize=desc.SampleDesc.Count=1;
    desc.BindFlags=D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
    ComPtr<ID3D11Texture2D> textures[2];
    ComPtr<ID3D11RenderTargetView> views[2];
    for (int i=0;i<2;++i) {
        check(device.gpu->CreateTexture2D(&desc,nullptr,&textures[i]));
        check(device.gpu->CreateRenderTargetView(textures[i].Get(),nullptr,&views[i]));
    }
    const pvr1::VideoConfig video{width/2,height,width,height,1000,1000,1,0};
    if (!video.valid()) throw std::runtime_error("Invalid stereo profile");
    std::mutex mutex;
    std::unique_lock guard(mutex);
    std::unique_ptr<pvr::AmfEncoder> encoder;
    std::vector<double> times;
    uint64_t bytes=0;
    unsigned keys=0;
    double initMs=0;
    const auto begin=Clock::now();
    for (unsigned frame=0;frame<count;++frame) {
        const unsigned half=count/2;
        const auto n=frame<half?frame:frame-half;
        if (n==0) {
            const auto start=Clock::now();
            encoder.reset();
            encoder=std::make_unique<pvr::AmfEncoder>();
            encoder->start(device.gpu.Get(),textures[0].Get(),textures[1].Get(),90,100,video);
            const auto ms=std::chrono::duration<double,std::milli>(Clock::now()-start).count();
            initMs+=ms;
            std::printf("%s: %s %.2f ms\n",name.c_str(),frame?"rebuild":"init",ms);
        }
        const int slot=int(frame%2);
        const float red[]={1,0,0,1},blue[]={0,0,1,1},green[]={0,1,0,1};
        const auto x=LONG((frame*17)%(width-128));
        const D3D11_RECT right{LONG(width/2),0,LONG(width),LONG(height)};
        const D3D11_RECT moving{x,LONG(height/3),x+128,LONG(2*height/3)};
        auto* view=views[slot].Get();
        device.context->ClearRenderTargetView(view,red);
        device.context->ClearView(view,blue,&right,1);
        device.context->ClearView(view,green,&moving,1);
        device.context->Flush();
        const bool request=n==0 || n==half/2;
        const auto start=Clock::now();
        encoder->submit(slot,n,request);
        const auto data=encoder->finish(guard,n);
        times.push_back(std::chrono::duration<double,std::milli>(Clock::now()-start).count());
        const bool idr=key(data);
        if (request && !idr) throw std::runtime_error("Missing VPS/SPS/PPS or requested IDR");
        if (idr) ++keys;
        file.write(reinterpret_cast<const char*>(data.data()),std::streamsize(data.size()));
        bytes+=data.size();
        encoder->release();
    }
    const auto elapsedMs=std::chrono::duration<double,std::milli>(Clock::now()-begin).count()-initMs;
    file.close();
    if (keys==count) throw std::runtime_error("No predictive frames");
    std::sort(times.begin(),times.end());
    std::printf("PASS %s frames=%u keys=%u bytes=%llu throughput=%.2f fps (excluding init/rebuild) "
                "submit-to-output ms p50=%.3f p95=%.3f max=%.3f\n",
                name.c_str(),count,keys,bytes,count*1000./elapsedMs,
                times[(count-1)/2],times[(count*95-1)/100],times.back());
}
} // namespace

int wmain(int argc,wchar_t** argv) {
    try {
        if (argc!=2 && argc!=3) throw std::runtime_error("Usage: amf_smoke.exe <output_directory> [frames]");
        const unsigned count=argc==3?std::stoul(argv[2]):180;
        if (count<8 || count>100000) throw std::runtime_error("Expected 8 to 100000 frames");
        Device device;
        fs::create_directories(argv[1]);
        exercise(device,argv[1],count,1920,1080);
        exercise(device,argv[1],count,3840,1776);
        return 0;
    } catch (HRESULT hr) { std::fprintf(stderr,"AMF smoke failed: HRESULT %08lx\n",static_cast<unsigned long>(hr)); }
    catch (const std::exception& e) { std::fprintf(stderr,"AMF smoke failed: %s\n",e.what()); }
    return 1;
}
