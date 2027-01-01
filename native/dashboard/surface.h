#pragma once
#include <windows.h>
#include <d3d11.h>
#include <wincodec.h>
#include <wrl/client.h>
#include <openvr.h>
#include <algorithm>
#include <cmath>
#include <cstdio>
#include <vector>

namespace dashboard {
using Microsoft::WRL::ComPtr;
using Buffer = std::vector<BYTE>;
constexpr UINT width = 1280, height = 875;
constexpr vr::HmdVector2_t mouseScale{{1024, 700}};

inline bool readAll(void* out, DWORD size) {
    while (size) {
        DWORD got{};
        if (!ReadFile(GetStdHandle(STD_INPUT_HANDLE), out, size, &got, nullptr) || !got) return false;
        out = static_cast<BYTE*>(out) + got;
        size -= got;
    }
    return true;
}

inline bool readPacket(Buffer& bytes, DWORD limit) {
    DWORD size{};
    if (!readAll(&size, sizeof size) || size > limit) return false;
    bytes.resize(size);
    return readAll(bytes.data(), size);
}

struct Canvas {
    ComPtr<IWICImagingFactory> factory;
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;
    ComPtr<ID3D11Texture2D> texture;
    Buffer pixels = Buffer(width * height * 4);

    bool init(int adapterIndex) {
        ComPtr<IDXGIFactory1> dxgi;
        ComPtr<IDXGIAdapter> adapter;
        if (FAILED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                                    IID_PPV_ARGS(&factory))) ||
            FAILED(CreateDXGIFactory1(IID_PPV_ARGS(&dxgi))) ||
            FAILED(dxgi->EnumAdapters(std::max(0, adapterIndex), &adapter)) ||
            FAILED(D3D11CreateDevice(adapter.Get(), D3D_DRIVER_TYPE_UNKNOWN, nullptr, 0,
                nullptr, 0, D3D11_SDK_VERSION, &device, nullptr, &context))) return false;
        D3D11_TEXTURE2D_DESC desc{};
        desc.Width = width;
        desc.Height = height;
        desc.MipLevels = desc.ArraySize = desc.SampleDesc.Count = 1;
        desc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
        desc.BindFlags = D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET;
        desc.MiscFlags = D3D11_RESOURCE_MISC_SHARED;
        return SUCCEEDED(device->CreateTexture2D(&desc, nullptr, &texture));
    }

    bool decode(Buffer& png) {
        ComPtr<IWICStream> stream;
        ComPtr<IWICBitmapDecoder> decoder;
        ComPtr<IWICBitmapFrameDecode> frame;
        ComPtr<IWICFormatConverter> converter;
        UINT w{}, h{};
        return !png.empty() && SUCCEEDED(factory->CreateStream(&stream)) &&
            SUCCEEDED(stream->InitializeFromMemory(png.data(), DWORD(png.size()))) &&
            SUCCEEDED(factory->CreateDecoderFromStream(stream.Get(), nullptr, WICDecodeMetadataCacheOnDemand, &decoder)) &&
            SUCCEEDED(decoder->GetFrame(0, &frame)) && SUCCEEDED(frame->GetSize(&w, &h)) &&
            w == width && h == height && SUCCEEDED(factory->CreateFormatConverter(&converter)) &&
            SUCCEEDED(converter->Initialize(frame.Get(), GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone,
                                            nullptr, 0, WICBitmapPaletteTypeCustom)) &&
            SUCCEEDED(converter->CopyPixels(nullptr, width * 4, UINT(pixels.size()), pixels.data()));
    }

    bool submit(vr::IVROverlay& api, vr::VROverlayHandle_t handle) {
        context->UpdateSubresource(texture.Get(), 0, nullptr, pixels.data(), width * 4, 0);
        context->Flush();
        vr::Texture_t image{texture.Get(), vr::TextureType_DirectX, vr::ColorSpace_Gamma};
        return api.SetOverlayTexture(handle, &image) == vr::VROverlayError_None;
    }
};

struct Pointer {
    float x{}, y{};
    bool held{}, moved{};
    void send(const char* type, int clicks = 0, float dx = 0, float dy = 0) {
        std::printf("{\"type\":\"%s\",\"x\":%.2f,\"y\":%.2f,\"button\":\"%s\","
                    "\"buttons\":%d,\"clickCount\":%d,\"deltaX\":%.2f,\"deltaY\":%.2f}\n",
                    type, x, y, clicks || held ? "left" : "none", int(held), clicks, dx, dy);
        moved = false;
    }
    void flush() { if (moved) send("mouseMoved"); }
    void leave() {
        x = y = -1;
        if (held) {
            held = false;
            send("mouseReleased", 1);
        }
        send("mouseMoved");
    }
    void event(const vr::VREvent_t& e) {
        const auto kind = e.eventType;
        if (kind == vr::VREvent_MouseLeave) return leave();
        if (kind == vr::VREvent_ScrollSmooth || kind == vr::VREvent_ScrollDiscrete) {
            flush();
            auto& s = e.data.scroll;
            if (std::isfinite(s.xdelta) && std::isfinite(s.ydelta))
                send("mouseWheel", 0, -120 * s.xdelta, -120 * s.ydelta);
            return;
        }
        if (kind != vr::VREvent_MouseMove && kind != vr::VREvent_MouseButtonDown &&
            kind != vr::VREvent_MouseButtonUp) return;
        auto& m = e.data.mouse;
        if (!std::isfinite(m.x) || !std::isfinite(m.y)) return;
        // OpenVR mouse space starts at bottom left. Our D3D texture and
        // Chromium CSS pixels both start at top left.
        x = m.x;
        y = mouseScale.v[1] - m.y;
        if (kind == vr::VREvent_MouseMove) { moved = true; return; }
        if (m.button != vr::VRMouseButton_Left) return;
        const bool down = kind == vr::VREvent_MouseButtonDown;
        if (down == held) return;
        flush();
        held = down;
        send(down ? "mousePressed" : "mouseReleased", 1);
    }
};
} // namespace dashboard
