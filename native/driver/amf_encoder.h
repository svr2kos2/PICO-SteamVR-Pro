#pragma once
#include "pvr1.hpp"
#include <d3d11.h>
#include <AMF/core/Factory.h>
#include <AMF/components/VideoEncoderHEVC.h>
#include <AMF/components/VideoEncoderVCE.h>
#include <chrono>
#include <cstdio>
#include <mutex>

namespace pvr {
// One AMF session per eye. DirectVideo owns both sessions and the two source
// slots. Its active slot stays immutable until both access units are released.
class AmfEncoder {
    HMODULE module{};
    amf::AMFContextPtr context;
    amf::AMFComponentPtr encoder;
    amf::AMFSurfacePtr input;
    amf::AMFBufferPtr output;
    ID3D11Texture2D* slots[2]{};
    bool avc=false, paired=false, retry=false, blockingQuery=false;
    uint32_t fps{};
    amf_int64 maxRate{};

    static void check(AMF_RESULT result,const wchar_t* operation) {
        if (result==AMF_OK) return;
        wchar_t message[192]{};
        swprintf_s(message,L"psvrp_pro: AMF %ls failed (%d)\n",operation,int(result));
        OutputDebugStringW(message);
        std::fwprintf(stderr,L"%ls",message);
        throw HRESULT(MAKE_HRESULT(SEVERITY_ERROR,FACILITY_ITF,0x300+int(result)));
    }
    template<class T>
    void set(const wchar_t* key,const T& value) {
        check(encoder->SetProperty(key,value),key);
    }
    amf_int64 bitrate(uint32_t mbps) const {
        const amf_int64 bits=amf_int64(mbps)*(paired ? 500000 : 1000000);
        if (!bits || (maxRate>0 && bits>maxRate)) throw HRESULT(DXGI_ERROR_UNSUPPORTED);
        return bits;
    }
    amf_pts time(uint32_t frame) const { return amf_pts(frame)*AMF_SECOND/fps; }

    void configure(const D3D11_TEXTURE2D_DESC& texture,uint32_t mbps,uint32_t preset) {
        // USAGE establishes defaults and must precede all other properties.
        if (avc) set(AMF_VIDEO_ENCODER_USAGE,AMF_VIDEO_ENCODER_USAGE_ULTRA_LOW_LATENCY);
        else set(AMF_VIDEO_ENCODER_HEVC_USAGE,AMF_VIDEO_ENCODER_HEVC_USAGE_ULTRA_LOW_LATENCY);
        amf::AMFCapsPtr caps;
        check(encoder->GetCaps(&caps),L"GetCaps");
        if (caps->GetAccelerationType()!=amf::AMF_ACCEL_HARDWARE) throw HRESULT(DXGI_ERROR_UNSUPPORTED);
        amf::AMFIOCapsPtr inputCaps;
        check(caps->GetInputCaps(&inputCaps),L"GetInputCaps");
        amf_int32 minW,maxW,minH,maxH;
        inputCaps->GetWidthRange(&minW,&maxW);
        inputCaps->GetHeightRange(&minH,&maxH);
        const auto size=AMFConstructSize(int(texture.Width),int(texture.Height));
        if (size.width<minW || size.height<minH || size.width>maxW || size.height>maxH)
            throw HRESULT(DXGI_ERROR_UNSUPPORTED);
        caps->GetProperty(avc?AMF_VIDEO_ENCODER_CAP_MAX_BITRATE:AMF_VIDEO_ENCODER_HEVC_CAP_MAX_BITRATE,&maxRate);
        const auto rate=bitrate(mbps);
        const auto vbv=(paired?2:1)*(rate/fps);
        const auto gop=paired?500u:fps;
        const auto frameRate=AMFConstructRate(fps,1);
        if (avc) {
            set(AMF_VIDEO_ENCODER_FRAMESIZE,size);
            set(AMF_VIDEO_ENCODER_FRAMERATE,frameRate);
            set(AMF_VIDEO_ENCODER_PROFILE,AMF_VIDEO_ENCODER_PROFILE_HIGH);
            set(AMF_VIDEO_ENCODER_QUALITY_PRESET,preset==5?AMF_VIDEO_ENCODER_QUALITY_PRESET_QUALITY:
                preset==3?AMF_VIDEO_ENCODER_QUALITY_PRESET_BALANCED:AMF_VIDEO_ENCODER_QUALITY_PRESET_SPEED);
            set(AMF_VIDEO_ENCODER_LOWLATENCY_MODE,true);
            set(AMF_VIDEO_ENCODER_B_PIC_PATTERN,0);
            set(AMF_VIDEO_ENCODER_CABAC_ENABLE,AMF_VIDEO_ENCODER_CALV);
            set(AMF_VIDEO_ENCODER_IDR_PERIOD,gop);
            set(AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD,AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CBR);
            set(AMF_VIDEO_ENCODER_RATE_CONTROL_SKIP_FRAME_ENABLE,false);
            set(AMF_VIDEO_ENCODER_TARGET_BITRATE,rate);
            set(AMF_VIDEO_ENCODER_VBV_BUFFER_SIZE,vbv);
            set(AMF_VIDEO_ENCODER_OUTPUT_COLOR_PROFILE,AMF_VIDEO_CONVERTER_COLOR_PROFILE_709);
            set(AMF_VIDEO_ENCODER_OUTPUT_TRANSFER_CHARACTERISTIC,AMF_COLOR_TRANSFER_CHARACTERISTIC_BT709);
            set(AMF_VIDEO_ENCODER_OUTPUT_COLOR_PRIMARIES,AMF_COLOR_PRIMARIES_BT709);
        } else {
            set(AMF_VIDEO_ENCODER_HEVC_FRAMESIZE,size);
            set(AMF_VIDEO_ENCODER_HEVC_FRAMERATE,frameRate);
            set(AMF_VIDEO_ENCODER_HEVC_PROFILE,AMF_VIDEO_ENCODER_HEVC_PROFILE_MAIN);
            set(AMF_VIDEO_ENCODER_HEVC_TIER,AMF_VIDEO_ENCODER_HEVC_TIER_HIGH);
            set(AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET,preset==5?AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET_QUALITY:
                preset==3?AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET_BALANCED:AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET_SPEED);
            set(AMF_VIDEO_ENCODER_HEVC_LOWLATENCY_MODE,true);
            set(AMF_VIDEO_ENCODER_HEVC_GOP_SIZE,gop);
            set(AMF_VIDEO_ENCODER_HEVC_NUM_GOPS_PER_IDR,1);
            set(AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD,AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_CBR);
            set(AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_SKIP_FRAME_ENABLE,false);
            set(AMF_VIDEO_ENCODER_HEVC_TARGET_BITRATE,rate);
            set(AMF_VIDEO_ENCODER_HEVC_VBV_BUFFER_SIZE,vbv);
            set(AMF_VIDEO_ENCODER_HEVC_OUTPUT_COLOR_PROFILE,AMF_VIDEO_CONVERTER_COLOR_PROFILE_709);
            set(AMF_VIDEO_ENCODER_HEVC_OUTPUT_TRANSFER_CHARACTERISTIC,AMF_COLOR_TRANSFER_CHARACTERISTIC_BT709);
            set(AMF_VIDEO_ENCODER_HEVC_OUTPUT_COLOR_PRIMARIES,AMF_COLOR_PRIMARIES_BT709);
        }
        // QueryOutput can wait for the device on supported runtimes. Older
        // drivers require explicit polling; neither path waits indefinitely.
        bool supported=false;
        caps->GetProperty(avc?AMF_VIDEO_ENCODER_CAP_QUERY_TIMEOUT_SUPPORT:
                          AMF_VIDEO_ENCODER_HEVC_CAP_QUERY_TIMEOUT_SUPPORT,&supported);
        blockingQuery=supported && encoder->SetProperty(avc?AMF_VIDEO_ENCODER_QUERY_TIMEOUT:
                                                      AMF_VIDEO_ENCODER_HEVC_QUERY_TIMEOUT,5)==AMF_OK;
        // Encoder format conversion consumes the same DX11 RGBA textures
        // as the compositor, without readback or a second graphics device.
        check(encoder->Init(amf::AMF_SURFACE_RGBA,size.width,size.height),L"Init RGBA");
    }
    void push() {
        const auto result=encoder->SubmitInput(input);
        retry=result==AMF_INPUT_FULL || result==AMF_DECODER_NO_FREE_SURFACES;
        // A lookahead configuration needing more pictures cannot satisfy
        // the single outstanding-frame contract. Fail both eyes together.
        if (!retry) check(result,L"SubmitInput");
    }
    void waitForOutput(uint32_t frame) {
        using Clock=std::chrono::steady_clock;
        const auto end=Clock::now()+std::chrono::seconds(2);
        do {
            if (retry) {
                Sleep(1);
                push();
                if (retry) continue;
            }
            amf::AMFDataPtr data;
            const auto result=encoder->QueryOutput(&data);
            if (result!=AMF_REPEAT) check(result,L"QueryOutput");
            if (data) {
                if (data->GetPts()!=time(frame)) throw E_UNEXPECTED;
                output=amf::AMFBufferPtr(data);
                if (!output || !output->GetNative() || !output->GetSize() || output->GetSize()>pvr1::max_hevc)
                    throw E_UNEXPECTED;
                return;
            }
            if (!blockingQuery) Sleep(1);
        } while (Clock::now()<end);
        throw HRESULT_FROM_WIN32(ERROR_TIMEOUT);
    }
public:
    AmfEncoder()=default;
    AmfEncoder(const AmfEncoder&)=delete;
    AmfEncoder& operator=(const AmfEncoder&)=delete;
    ~AmfEncoder() {
        // Forced disconnect and the other eye failing can both leave this
        // session in flight. Discard it, never drain it into the next pair.
        output.Release();
        input.Release();
        if (encoder) {
            encoder->Terminate();
            encoder.Release();
        }
        if (context) {
            context->Terminate();
            context.Release();
        }
        if (module) FreeLibrary(module);
    }
    void start(ID3D11Device* device,ID3D11Texture2D* first,ID3D11Texture2D* second,
               uint32_t hz,uint32_t mbps,const pvr1::VideoConfig& video) {
        if (module || !device || !first || !second || !hz) throw E_INVALIDARG;
        D3D11_TEXTURE2D_DESC desc{};
        first->GetDesc(&desc);
        if (desc.Format!=DXGI_FORMAT_R8G8B8A8_UNORM) throw E_INVALIDARG;
        slots[0]=first;
        slots[1]=second;
        fps=hz;
        paired=video.aadt();
        if (video.av1() || video.tenBit() || video.planar()) throw HRESULT(DXGI_ERROR_UNSUPPORTED);
        avc=video.avc();
        module=LoadLibraryExW(AMF_DLL_NAME,nullptr,LOAD_LIBRARY_SEARCH_SYSTEM32);
        if (!module) throw HRESULT_FROM_WIN32(GetLastError());
        const auto init=std::bit_cast<AMFInit_Fn>(GetProcAddress(module,AMF_INIT_FUNCTION_NAME));
        if (!init) throw HRESULT_FROM_WIN32(GetLastError());
        amf::AMFFactory* factory{};
        check(init(AMF_FULL_VERSION,&factory),L"AMFInit");
        check(factory->CreateContext(&context),L"CreateContext");
        check(context->InitDX11(device),L"InitDX11");
        check(factory->CreateComponent(context,avc?AMFVideoEncoderVCE_AVC:AMFVideoEncoder_HEVC,&encoder),
              L"CreateComponent");
        configure(desc,mbps,video.preset);
    }
    void changePairedRate(uint32_t mbps) {
        if (!paired || input) throw E_UNEXPECTED;
        // AMF's HEVC VBV size is static. Only update the dynamic CBR target
        // here, so a failed second eye can roll back the first in one call.
        set(avc?AMF_VIDEO_ENCODER_TARGET_BITRATE:AMF_VIDEO_ENCODER_HEVC_TARGET_BITRATE,bitrate(mbps));
    }
    void submit(int slot,uint32_t frame,bool idr) {
        if (input || slot<0 || slot>1) throw E_UNEXPECTED;
        // Use a fresh AMF wrapper so per-picture IDR flags cannot leak to
        // a subsequent frame when DirectVideo reuses the same target.
        check(context->CreateSurfaceFromDX11Native(slots[slot],&input,nullptr),L"CreateSurfaceFromDX11Native");
        input->SetPts(time(frame));
        input->SetDuration(AMF_SECOND/fps);
        if (idr && avc) {
            check(input->SetProperty(AMF_VIDEO_ENCODER_FORCE_PICTURE_TYPE,AMF_VIDEO_ENCODER_PICTURE_TYPE_IDR),L"AVC IDR");
            check(input->SetProperty(AMF_VIDEO_ENCODER_INSERT_SPS,true),L"AVC SPS");
            check(input->SetProperty(AMF_VIDEO_ENCODER_INSERT_PPS,true),L"AVC PPS");
        } else if (idr) {
            check(input->SetProperty(AMF_VIDEO_ENCODER_HEVC_FORCE_PICTURE_TYPE,AMF_VIDEO_ENCODER_HEVC_PICTURE_TYPE_IDR),L"HEVC IDR");
            check(input->SetProperty(AMF_VIDEO_ENCODER_HEVC_INSERT_HEADER,true),L"HEVC header");
        }
        push();
    }
    std::span<const uint8_t> finish(std::unique_lock<std::mutex>& guard,uint32_t frame) {
        if (!input || output || !guard.owns_lock()) throw E_UNEXPECTED;
        // The worker is the sole AMF caller. D3D11 multithread protection
        // allows the compositor to draw the other slot while AMF runs.
        guard.unlock();
        try { waitForOutput(frame); }
        catch (...) { guard.lock(); throw; }
        guard.lock();
        return {static_cast<const uint8_t*>(output->GetNative()),output->GetSize()};
    }
    void release() {
        output.Release();
        input.Release();
    }
};
} // namespace pvr
