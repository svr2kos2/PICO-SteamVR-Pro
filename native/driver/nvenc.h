#pragma once
#include "pvr1.hpp"
#include <d3d11.h>
#include <nvEncodeAPI.h>
#include <mutex>

namespace pvr {
inline constexpr uint32_t aadtGop = 500;

// Owned solely by the encode thread. Restarting creates an independent IDR.
class NvEncoder {
    HMODULE module = nullptr;
    NV_ENCODE_API_FUNCTION_LIST nv{};
    void *session = nullptr;
    NV_ENC_OUTPUT_PTR output = nullptr;
    NV_ENC_REGISTERED_PTR registered[2]{};
    NV_ENC_EVENT_PARAMS done{};
    bool eventRegistered = false;
    NV_ENC_INPUT_PTR input = nullptr;
    bool submitted = false;
    bool locked = false;
    uint32_t codedW=0, codedH=0;
    NV_ENC_INITIALIZE_PARAMS initial{};
    NV_ENC_CONFIG settings{};
    static void setRate(NV_ENC_RC_PARAMS& rc,uint32_t fps,uint32_t mbps,bool paired) {
        rc.averageBitRate = rc.maxBitRate = mbps * (paired ? 500000u : 1000000u);
        // Capacity in bits. Two AVC budgets sustained the paired decoder on
        // B3110, while three saturated it with dense full-field motion.
        rc.vbvBufferSize = rc.vbvInitialDelay = (paired ? 2u : 1u) * (rc.averageBitRate / fps);
    }
    static void check(NVENCSTATUS status) {
        if (status != NV_ENC_SUCCESS) throw HRESULT(MAKE_HRESULT(SEVERITY_ERROR, FACILITY_ITF, 0x200 + status));
    }
public:
    NvEncoder() = default;
    NvEncoder(const NvEncoder &) = delete;
    ~NvEncoder() {
        if (session) {
            if (submitted && eventRegistered) WaitForSingleObject(done.completionEvent,5000);
            if (locked) nv.nvEncUnlockBitstream(session, output);
            if (input) nv.nvEncUnmapInputResource(session, input);
            for (auto resource : registered)
                if (resource) nv.nvEncUnregisterResource(session, resource);
            if (eventRegistered) nv.nvEncUnregisterAsyncEvent(session, &done);
            if (output) nv.nvEncDestroyBitstreamBuffer(session, output);
            nv.nvEncDestroyEncoder(session);
        }
        if (done.completionEvent) CloseHandle(done.completionEvent);
        if (module) FreeLibrary(module);
    }
    void start(ID3D11Device *device, ID3D11Texture2D *first, ID3D11Texture2D *second,
               uint32_t fps, uint32_t mbps, const pvr1::VideoConfig& video) {
        const bool avc=video.avc();
        const auto depth=video.tenBit()?NV_ENC_BIT_DEPTH_10:NV_ENC_BIT_DEPTH_8;
        const GUID presetId = video.preset == 5 ? NV_ENC_PRESET_P5_GUID :
                              video.preset == 3 ? NV_ENC_PRESET_P3_GUID : NV_ENC_PRESET_P1_GUID;
        D3D11_TEXTURE2D_DESC desc{};
        first->GetDesc(&desc);
        codedW = desc.Width; codedH = desc.Height;
        module = LoadLibraryExW(L"nvEncodeAPI64.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
        if (!module) throw HRESULT_FROM_WIN32(GetLastError());
        using Fn = decltype(&NvEncodeAPICreateInstance);
        auto create = std::bit_cast<Fn>(GetProcAddress(module, "NvEncodeAPICreateInstance"));
        if (!create) throw HRESULT_FROM_WIN32(GetLastError());
        nv.version = NV_ENCODE_API_FUNCTION_LIST_VER;
        check(create(&nv));
        NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS open{};
        open.version = NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER;
        open.apiVersion = NVENCAPI_VERSION;
        open.deviceType = NV_ENC_DEVICE_TYPE_DIRECTX;
        open.device = device;
        check(nv.nvEncOpenEncodeSessionEx(&open, &session));
        NV_ENC_PRESET_CONFIG preset{};
        preset.version = NV_ENC_PRESET_CONFIG_VER;
        preset.presetCfg.version = NV_ENC_CONFIG_VER;
        const auto tune = NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY;
        const auto codec=video.av1() ? NV_ENC_CODEC_AV1_GUID : avc ? NV_ENC_CODEC_H264_GUID : NV_ENC_CODEC_HEVC_GUID;
        check(nv.nvEncGetEncodePresetConfigEx(session, codec,
                                              presetId, tune, &preset));
        auto &cfg = preset.presetCfg;
        cfg.profileGUID = video.av1() ? NV_ENC_AV1_PROFILE_MAIN_GUID : avc ? NV_ENC_H264_PROFILE_HIGH_GUID :
                          video.tenBit()?NV_ENC_HEVC_PROFILE_MAIN10_GUID:NV_ENC_HEVC_PROFILE_MAIN_GUID;
        cfg.gopLength = video.aadt() ? aadtGop : fps;
        cfg.frameIntervalP = 1;
        auto &rc = cfg.rcParams;
        rc.rateControlMode = NV_ENC_PARAMS_RC_CBR;
        setRate(rc,fps,mbps,video.aadt());
        rc.multiPass = NV_ENC_MULTI_PASS_DISABLED;
        rc.enableLookahead = 0;
        rc.zeroReorderDelay = 1;
        auto configure=[&](auto& c) {
            c.idrPeriod = cfg.gopLength;
            c.repeatSPSPPS = 1;
            c.enableFillerDataInsertion = 0;
            c.chromaFormatIDC = 1;
            c.inputBitDepth = c.outputBitDepth = depth;
        };
        auto &params=cfg.encodeCodecConfig;
        if (avc) {
            configure(params.h264Config);
            // Dual 2176x3136 AVC at 90 Hz can outrun B3110's CABAC decode
            // throughput on dense motion. Keep the bitrate and VBV budgets.
            params.h264Config.entropyCodingMode=NV_ENC_H264_ENTROPY_CODING_MODE_CAVLC;
        } else if (video.av1()) {
            auto& c=params.av1Config;
            c.idrPeriod=cfg.gopLength;
            c.repeatSeqHdr=1;
            c.disableSeqHdr=0;
            c.outputAnnexBFormat=0; // Low-overhead OBUs with internal sizes.
            c.enableBitstreamPadding=0;
            c.chromaFormatIDC=1;
            c.inputBitDepth=c.outputBitDepth=depth;
            c.colorPrimaries=NV_ENC_VUI_COLOR_PRIMARIES_BT709;
            c.transferCharacteristics=NV_ENC_VUI_TRANSFER_CHARACTERISTIC_BT709;
            c.matrixCoefficients=NV_ENC_VUI_MATRIX_COEFFS_BT709;
            c.colorRange=0;
        } else {
            configure(params.hevcConfig);
            params.hevcConfig.tier = NV_ENC_TIER_HEVC_HIGH;
        }
        if (!video.av1()) {
            auto &vui = avc ? params.h264Config.h264VUIParameters : params.hevcConfig.hevcVUIParameters;
            vui.videoSignalTypePresentFlag = vui.colourDescriptionPresentFlag = 1;
            vui.colourPrimaries = NV_ENC_VUI_COLOR_PRIMARIES_BT709;
            vui.transferCharacteristics = NV_ENC_VUI_TRANSFER_CHARACTERISTIC_BT709;
            vui.colourMatrix = NV_ENC_VUI_MATRIX_COEFFS_BT709;
        }
        NV_ENC_INITIALIZE_PARAMS init{};
        init.version = NV_ENC_INITIALIZE_PARAMS_VER;
        init.encodeGUID = codec;
        init.presetGUID = presetId;
        init.tuningInfo = tune;
        init.encodeWidth = init.darWidth = codedW;
        init.encodeHeight = init.darHeight = codedH;
        init.frameRateNum = fps;
        init.frameRateDen = 1;
        init.enablePTD = 1;
        init.encodeConfig = &cfg;
        auto capability=[&](NV_ENC_CAPS id) {
            NV_ENC_CAPS_PARAM caps{};
            caps.version=NV_ENC_CAPS_PARAM_VER;
            caps.capsToQuery=id;
            int value=0;
            check(nv.nvEncGetEncodeCaps(session,init.encodeGUID,&caps,&value));
            return value;
        };
        // Hardware caps apply only to the compressed stereo texture.
        if (int(codedW)>capability(NV_ENC_CAPS_WIDTH_MAX) ||
            int(codedH)>capability(NV_ENC_CAPS_HEIGHT_MAX) ||
            int(codedW)<capability(NV_ENC_CAPS_WIDTH_MIN) ||
            int(codedH)<capability(NV_ENC_CAPS_HEIGHT_MIN)) throw HRESULT(DXGI_ERROR_UNSUPPORTED);
        if (video.tenBit() && !capability(NV_ENC_CAPS_SUPPORT_10BIT_ENCODE)) throw HRESULT(DXGI_ERROR_UNSUPPORTED);
        const int async=capability(NV_ENC_CAPS_ASYNC_ENCODE_SUPPORT);
        init.enableEncodeAsync=async!=0;
        check(nv.nvEncInitializeEncoder(session, &init));
        initial=init;
        initial.encodeConfig=nullptr;
        settings=cfg;
        if (async) {
            done.version=NV_ENC_EVENT_PARAMS_VER;
            done.completionEvent=CreateEventW(nullptr,FALSE,FALSE,nullptr);
            if (!done.completionEvent) throw HRESULT_FROM_WIN32(GetLastError());
            check(nv.nvEncRegisterAsyncEvent(session,&done));
            eventRegistered=true;
        }
        NV_ENC_CREATE_BITSTREAM_BUFFER stream{};
        stream.version = NV_ENC_CREATE_BITSTREAM_BUFFER_VER;
        check(nv.nvEncCreateBitstreamBuffer(session, &stream));
        output = stream.bitstreamBuffer;
        NV_ENC_REGISTER_RESOURCE reg{};
        reg.version = NV_ENC_REGISTER_RESOURCE_VER;
        reg.resourceType = NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX;
        reg.width = codedW;
        reg.height = codedH;
        reg.bufferFormat = video.tenBit()?NV_ENC_BUFFER_FORMAT_ABGR10:NV_ENC_BUFFER_FORMAT_ABGR;
        reg.bufferUsage = NV_ENC_INPUT_IMAGE;
        for (int i=0;i<2;++i) {
            reg.resourceToRegister = i ? second : first;
            reg.registeredResource=nullptr;
            check(nv.nvEncRegisterResource(session, &reg));
            registered[i] = reg.registeredResource;
        }
    }
    bool supportsTenBit(GUID codec) const {
        NV_ENC_CAPS_PARAM q{};
        q.version=NV_ENC_CAPS_PARAM_VER;
        q.capsToQuery=NV_ENC_CAPS_SUPPORT_10BIT_ENCODE;
        int value=0;
        return nv.nvEncGetEncodeCaps(session,codec,&q,&value)==NV_ENC_SUCCESS && value;
    }
    bool supportsAv1() const {
        GUID ids[16]{};
        uint32_t count=0;
        if (nv.nvEncGetEncodeGUIDs(session,ids,16,&count)!=NV_ENC_SUCCESS) return false;
        for (uint32_t i=0;i<count && i<16;++i) if (ids[i]==NV_ENC_CODEC_AV1_GUID) return true;
        return false;
    }

    void changePairedRate(uint32_t mbps) {
        NV_ENC_RECONFIGURE_PARAMS params{};
        params.version=NV_ENC_RECONFIGURE_PARAMS_VER;
        params.reInitEncodeParams=initial;
        auto next=settings;
        setRate(next.rcParams,initial.frameRateNum,mbps,true);
        params.reInitEncodeParams.encodeConfig=&next;
        check(nv.nvEncReconfigureEncoder(session,&params));
        settings=next;
    }

    void submit(int slot,uint32_t frame,bool idr) {
        NV_ENC_MAP_INPUT_RESOURCE map{};
        map.version = NV_ENC_MAP_INPUT_RESOURCE_VER;
        map.registeredResource = registered[slot];
        check(nv.nvEncMapInputResource(session, &map));
        input = map.mappedResource;
        NV_ENC_PIC_PARAMS pic{};
        pic.version = NV_ENC_PIC_PARAMS_VER;
        pic.inputBuffer = input;
        pic.inputWidth = codedW;
        pic.inputHeight = codedH;
        pic.bufferFmt = map.mappedBufferFmt;
        pic.outputBitstream = output;
        pic.pictureStruct = NV_ENC_PIC_STRUCT_FRAME;
        pic.inputTimeStamp = frame;
        pic.completionEvent = done.completionEvent;
        if (idr)
            pic.encodePicFlags = NV_ENC_PIC_FLAG_FORCEIDR | NV_ENC_PIC_FLAG_OUTPUT_SPSPPS;
        check(nv.nvEncEncodePicture(session, &pic));
        submitted=true;
    }

    std::span<const uint8_t> finish(std::unique_lock<std::mutex>& guard,uint32_t frame) {
        // NVENC owns this input until completion. Only release the device
        // while waiting on the event, never inside a DXGI/NVENC API call.
        if (eventRegistered) {
            guard.unlock();
            DWORD result = WaitForSingleObject(done.completionEvent, 5000);
            guard.lock();
            submitted=false;
            if (result==WAIT_TIMEOUT) throw HRESULT_FROM_WIN32(ERROR_TIMEOUT);
            if (result!=WAIT_OBJECT_0) throw E_FAIL;
        }
        NV_ENC_LOCK_BITSTREAM lock{};
        lock.version = NV_ENC_LOCK_BITSTREAM_VER;
        lock.outputBitstream = output;
        check(nv.nvEncLockBitstream(session, &lock));
        submitted=false;
        locked = true;
        const auto size = lock.bitstreamSizeInBytes;
        if (!size || size > pvr1::max_hevc || lock.outputTimeStamp != frame) throw E_UNEXPECTED;
        return {static_cast<const uint8_t*>(lock.bitstreamBufferPtr),size};
    }
    void release() {
        check(nv.nvEncUnlockBitstream(session, output));
        locked = false;
        check(nv.nvEncUnmapInputResource(session, input));
        input = nullptr;
    }
};
} // namespace pvr
