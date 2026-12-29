#pragma once
#include "direct_pose.h"
#include "direct_composite.h"
#include <d3d10.h>
#include <dxgi1_2.h>
#include <nvEncodeAPI.h>
#include <condition_variable>
#include <functional>
#include <memory>
#include <thread>

namespace pvr {
using Steady = std::chrono::steady_clock;
inline constexpr uint32_t aadtGop = 500;

struct Submission {
    PublishedPose source;
    uint64_t copyQpc{};
    Steady::time_point start;
    Focus focus;
    uint32_t flags;
    bool quad;
};

// Owned solely by the encode thread. Restarting creates an independent IDR.
class Encoder {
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
    Encoder() = default;
    Encoder(const Encoder &) = delete;
    ~Encoder() {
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
        const auto codec=avc ? NV_ENC_CODEC_H264_GUID : NV_ENC_CODEC_HEVC_GUID;
        check(nv.nvEncGetEncodePresetConfigEx(session, codec,
                                              presetId, tune, &preset));
        auto &cfg = preset.presetCfg;
        cfg.profileGUID = avc ? NV_ENC_H264_PROFILE_HIGH_GUID : NV_ENC_HEVC_PROFILE_MAIN_GUID;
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
            c.inputBitDepth = c.outputBitDepth = NV_ENC_BIT_DEPTH_8;
        };
        auto &params=cfg.encodeCodecConfig;
        if (avc) {
            configure(params.h264Config);
            // Dual 2176x3136 AVC at 90 Hz can outrun B3110's CABAC decode
            // throughput on dense motion. Keep the bitrate and VBV budgets.
            params.h264Config.entropyCodingMode=NV_ENC_H264_ENTROPY_CODING_MODE_CAVLC;
        } else {
            configure(params.hevcConfig);
            params.hevcConfig.tier = NV_ENC_TIER_HEVC_HIGH;
        }
        auto &vui = avc ? params.h264Config.h264VUIParameters : params.hevcConfig.hevcVUIParameters;
        vui.videoSignalTypePresentFlag = vui.colourDescriptionPresentFlag = 1;
        vui.colourPrimaries = NV_ENC_VUI_COLOR_PRIMARIES_BT709;
        vui.transferCharacteristics = NV_ENC_VUI_TRANSFER_CHARACTERISTIC_BT709;
        vui.colourMatrix = NV_ENC_VUI_MATRIX_COEFFS_BT709;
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
        reg.bufferFormat = NV_ENC_BUFFER_FORMAT_ABGR; // little-endian R8G8B8A8
        reg.bufferUsage = NV_ENC_INPUT_IMAGE;
        for (int i=0;i<2;++i) {
            reg.resourceToRegister = i ? second : first;
            reg.registeredResource=nullptr;
            check(nv.nvEncRegisterResource(session, &reg));
            registered[i] = reg.registeredResource;
        }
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

// The immediate context and NVENC session share one lock. While NVENC owns a
// surface the compositor may replace only the other (not yet submitted) one.
class DirectVideo {
    struct Slot {
        ComPtr<ID3D11Texture2D> target[2];
        bool hasCoverage=false;
        Submission timing{};
    };
    using Slots=std::array<Slot,2>;
    Slots slots;
    std::mutex device;
    std::condition_variable ready;
    std::thread worker;
    std::atomic<bool> quitting{true};
    int active=-1, pending=-1;
    HRESULT failure=S_OK;
    pvr1::Layout *channel=nullptr;
    std::function<PublishedPose()> readPose;
    ComPtr<ID3D11Device> dev;
    ComPtr<ID3D11DeviceContext> context;
    std::vector<uint8_t> aux;
    std::unique_ptr<Encoder[]> encoder;
    std::vector<uint8_t> joined;
    unsigned streams=1;
    uint32_t frame=0;
    pvr1::VideoConfig config{};
    uint32_t mbps=0,configId=0;
    std::atomic<uint32_t> renderSide{0};
    // Optional mirror in the OpenXR mapping. The device mutex serializes
    // binding with reconfiguration. The mapping outlives the worker.
    uint32_t* sharedRenderSide{};

    HRESULT createDevice() {
        ComPtr<IDXGIFactory1> factory;
        auto hr=CreateDXGIFactory1(IID_PPV_ARGS(&factory));
        if (FAILED(hr)) return hr;
        for (unsigned i=0;; ++i) {
            ComPtr<IDXGIAdapter1> adapter;
            hr=factory->EnumAdapters1(i,&adapter);
            if (FAILED(hr)) return hr;
            DXGI_ADAPTER_DESC1 d{};
            if (FAILED(adapter->GetDesc1(&d)) || d.VendorId!=0x10de || (d.Flags&DXGI_ADAPTER_FLAG_SOFTWARE))
                continue;
            hr=D3D11CreateDevice(adapter.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,nullptr,0,D3D11_SDK_VERSION,&dev,nullptr,&context);
            if (SUCCEEDED(hr)) return hr;
        }
    }

    Slots makeTargets(const pvr1::VideoConfig& layout) {
        D3D11_TEXTURE2D_DESC d{};
        d.Width=layout.video_width; d.Height=layout.video_height;
        d.MipLevels=d.ArraySize=d.SampleDesc.Count=1;
        d.Format=DXGI_FORMAT_R8G8B8A8_UNORM;
        d.BindFlags=D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
        // The colour viewport is identical on both canvases. Only the
        // tall canvas has storage for a separate alpha band.
        std::vector<uint32_t> canvas;
        if (layout.aadt()) {
            canvas.resize(d.Width*d.Height,0xff000000);
            const auto tier=layout.tier();
            if (d.Height==tier.height) {
                const auto end=tier.color+(tier.color+2)/3;
                for (unsigned y=tier.color;y<end;++y)
                    std::fill_n(canvas.data()+d.Width*y,tier.color,0xffffffffu);
            }
        }
        D3D11_SUBRESOURCE_DATA initial{canvas.data(),d.Width*4,0};
        Slots next;
        for (auto& s:next) for (unsigned i=0;i<streams;++i) {
            const auto hr=dev->CreateTexture2D(&d,layout.aadt()?&initial:nullptr,&s.target[i]);
            if (FAILED(hr)) throw hr;
        }
        return next;
    }

    std::unique_ptr<Encoder[]> makeEncoders(const Slots& targets,uint32_t rate,
                                            const pvr1::VideoConfig& layout) {
        auto next=std::make_unique<Encoder[]>(streams);
        for (unsigned i=0;i<streams;++i)
            next[i].start(dev.Get(),targets[0].target[i].Get(),targets[1].target[i].Get(),
                          channel->header.fps,rate,layout);
        return next;
    }

    void initializeEncoder() {
        encoder=makeEncoders(slots,mbps,config);
        frame=0;
    }

    // Called only by the worker, between complete pairs and after the host
    // consumed the last frame. Never block a keyed-mutex handoff to build
    // the replacement. The old pair remains usable if either new eye fails.
    void reconfigure(std::unique_lock<std::mutex>& guard,const pvr1::VideoConfig& next,uint32_t rate) {
        const bool resize=next.render_width!=config.render_width;
        if (resize || next.preset!=config.preset || next.avc()!=config.avc()) {
            guard.unlock();
            try {
                // On codec/preset changes only the registrations change. These
                // texture handles stay put while Present draws the next pair.
                Slots targets;
                if (resize) targets=makeTargets(next);
                auto pair=makeEncoders(resize?targets:slots,rate,next);
                guard.lock();
                encoder.swap(pair);
                if (resize) {
                    // Only an old-size drawing is incompatible with the next pair.
                    pending=-1;
                    slots.swap(targets);
                    renderSide.store(next.render_width);
                }
                frame=0;
                config=next;
            } catch (...) {
                guard.lock();
                throw;
            }
        } else if (rate!=mbps && encoder) {
            encoder[0].changePairedRate(rate);
            try {
                encoder[1].changePairedRate(rate);
            } catch (...) {
                // Never publish a pair at mismatched rates. If the rollback
                // itself fails, the normal recovery path recreates both eyes.
                try { encoder[0].changePairedRate(mbps); }
                catch (...) { encoder.reset(); }
                throw;
            }
        }
        mbps=rate;
    }

    void handleRequest(std::unique_lock<std::mutex>& guard) {
        auto& ctl=channel->video_control;
        if (!pvr1::Atomic(ctl.capability).load(std::memory_order_acquire)) return;
        const auto id=pvr1::Atomic(ctl.request_id).load(std::memory_order_acquire);
        if (!id || id==pvr1::Atomic(ctl.reply_id).load(std::memory_order_relaxed)) return;
        HRESULT hr=S_OK;
        try {
            const auto next=ctl.requested(config);
            if (!next) throw E_INVALIDARG;
            reconfigure(guard,*next,ctl.mbps);
            configId=id;
            if (sharedRenderSide)
                pvr1::Atomic(*sharedRenderSide).store(config.render_width,std::memory_order_release);
        } catch (HRESULT error) { hr=error; }
        catch (...) { hr=E_FAIL; }
        ctl.error=uint32_t(hr);
        pvr1::Atomic(ctl.reply_id).store(id,std::memory_order_release);
    }

    void encode(std::unique_lock<std::mutex>& guard,const Submission& sample) {
        const bool recover=pvr1::Atomic(channel->request_idr).exchange(0,std::memory_order_acq_rel)!=0;
        const bool idr=recover || frame%(streams==2 ? aadtGop : channel->header.fps)==0;
        const auto submitQpc=qpcNow();
        // Dispatch both sessions before waiting on either eye. No partial
        // access unit is published. A failure restarts the pair together.
        for (unsigned i=0;i<streams;++i) encoder[i].submit(active,frame,idr);
        auto payload=encoder[0].finish(guard,frame);
        if (streams==2) {
            const auto right=encoder[1].finish(guard,frame);
            const auto left=uint32_t(payload.size());
            if (left<5 || right.size()<5 || left+right.size()+4>pvr1::max_hevc) throw E_UNEXPECTED;
            joined.resize(left+right.size()+4);
            std::memcpy(joined.data(),payload.data(),left);
            std::memcpy(joined.data()+left,right.data(),right.size());
            std::memcpy(joined.data()+left+right.size(),&left,4);
            payload=joined;
        }
        const auto us=std::chrono::duration_cast<std::chrono::microseconds>(Steady::now()-sample.start).count();
        pvr1::Picture packet{sample.source.packet(),payload,aux};
        packet.left=sample.focus.eye[0];
        packet.right=sample.focus.eye[1];
        packet.focus_ns=sample.focus.ns;
        packet.focus_flags=sample.flags;
        packet.quad_mode=sample.quad ? (sample.focus.ns ? 2u : 1u) : 0u;
        packet.published_qpc=sample.source.publishedQpc;
        packet.copy_qpc=sample.copyQpc;
        packet.submit_qpc=submitQpc;
        packet.encode_us=static_cast<uint32_t>(us);
        // A disconnect can happen during either encoder wait. Release both
        // bitstreams normally, but never resume from a discarded reference.
        if (!accepts(sample.source))
            pvr1::Atomic(channel->request_idr).store(1,std::memory_order_release);
        else if (pvr1::try_publish(*channel,packet,GetTickCount64(),config,configId)!=pvr1::Result::published)
            throw E_UNEXPECTED;
        ++frame;
        for (unsigned i=0;i<streams;++i) encoder[i].release();
    }

    void run() {
        std::unique_lock guard(device);
        while (!quitting.load()) {
            const auto wake=[this] { return pending>=0 || quitting.load(); };
            if (streams==2) ready.wait_for(guard,std::chrono::milliseconds(5),wake);
            else ready.wait(guard,wake);
            if (quitting.load()) break;
            // Poll ACK on the worker only. No new access unit is made until
            // the prior one has been consumed, so the prediction chain holds.
            if (!pvr1::writable(*channel)) {
                ready.wait_for(guard,std::chrono::milliseconds(1));
                continue;
            }
            // Do not age out a fresh drawing solely because opening the new
            // encoder sessions took longer than one display interval.
            const auto cutoff=Steady::now()-std::chrono::microseconds(1000000/channel->header.fps);
            if (streams==2) handleRequest(guard);
            if (pending<0 || quitting.load()) continue;
            active=std::exchange(pending,-1);
            const auto &s=slots[active].timing;
            try {
                if (s.start>=cutoff && accepts(s.source)) {
                    if (!encoder) initializeEncoder();
                    encode(guard,s);
                }
            } catch (HRESULT hr) {
                failure=hr;
            } catch (...) {
                failure=E_FAIL;
            }
            active=-1;
            if (FAILED(failure)) {
                encoder.reset();
                ready.wait_for(guard,std::chrono::seconds(1),[this]{return quitting.load();});
            }
        }
    }
public:
    DirectVideo() = default;
    DirectVideo(const DirectVideo&) = delete;
    ~DirectVideo() { stop(); }

    PublishedPose latest() const { return readPose(); }
    bool accepts(const PublishedPose& source) const {
        const auto recent=latest();
        return currentSource(channel->header,source,recent,GetTickCount64());
    }

    HRESULT start(pvr1::Layout &slot,std::function<PublishedPose()> read) {
        if (!pvr1::configured(slot)) return E_INVALIDARG;
        channel=&slot;
        readPose=std::move(read);
        auto hr=createDevice();
        if (FAILED(hr)) return hr;
        ComPtr<ID3D10Multithread> protection;
        if (FAILED(hr=dev.As(&protection))) return hr;
        protection->SetMultithreadProtected(TRUE);

        // Reactivation in the same mapping retains the last accepted
        // configuration. A newly created mapping always has a zero reply.
        if (!configId || !pvr1::Atomic(slot.video_control.reply_id).load()) {
            config=pvr1::video_config(slot);
            mbps=slot.header.mbps;
            configId=0;
        }
        try {
            streams=config.aadt()?2:1;
            slots=makeTargets(config);
            renderSide.store(config.aadt()?config.render_width:0);
            // A constant valid RG8 plane avoids GPU readback in opaque mode.
            aux.resize(pvr1::aux_bytes);
            for (size_t i=0; i<aux.size(); i+=2) aux[i]=255;
            initializeEncoder();
            quitting=false;
            worker=std::thread(&DirectVideo::run,this);
        } catch (HRESULT error) {
            return error;
        } catch (...) {
            return E_FAIL;
        }
        return S_OK;
    }

    void stop() {
        quitting=true;
        if (worker.joinable()) {
            {
                std::lock_guard guard(device);
                pending=-1;
            }
            ready.notify_one();
            worker.join();
        }
        encoder.reset();
        for (auto &s:slots) s={};
        sharedRenderSide=nullptr;
        renderSide.store(0);
        active=pending=-1;
        failure=S_OK;
        context.Reset();
        dev.Reset();
        channel=nullptr;
        readPose={};
    }

    ID3D11Device *graphicsDevice() const { return dev.Get(); }
    uint32_t currentRenderSide() const noexcept { return renderSide.load(); }
    void shareRenderSide(uint32_t& target) {
        std::lock_guard guard(device);
        sharedRenderSide=&target;
        pvr1::Atomic(target).store(currentRenderSide(),std::memory_order_release);
    }
    std::unique_lock<std::mutex> lockContext() { return std::unique_lock(device); }

    HRESULT enqueueLocked(const std::unique_lock<std::mutex>& guard, const PublishedPose& source,
                          DirectComposite& composite, const std::vector<DirectLayer>& layers) {
        if (!guard.owns_lock() || guard.mutex()!=&device || !channel) return E_UNEXPECTED;
        if (FAILED(failure)) return std::exchange(failure,S_OK);
        if (streams==2) composite.selectTier(config);
        const int index=active==0 ? 1 : 0;
        pending=-1;
        Slot &slot=slots[index];
        // Capture once while this backbuffer is exclusively owned. Only
        // this snapshot crosses the NVENC wait, even if a newer gaze arrives.
        // A game may keep its swapchains across live VID4 switches. Snap
        // its render-time gaze only after selecting this slot's active tier.
        const bool quad=!layers.empty() && layers.front().quad;
        const Focus focus=quad ? layers.front().renderedFocus(config.tier()) : composite.snapshot(channel->header,source);
        slot.timing={source,qpcNow(),Steady::now(),focus,config.dynamic()?0u:1u,quad};
        // The band is part of each encoder surface. Clear each reused slot
        // once when overlays disappear, the setting changes or a peer leaves.
        const bool requested=streams==2 && config.video_height>config.video_width &&
            pvr1::Atomic(channel->overlay_band).load(std::memory_order_acquire)==1;
        const auto band=DirectComposite::selectBand(layers,requested,slot.hasCoverage);
        auto hr=composite.draw(context.Get(),layers,slot.target[0].Get(),slot.timing.focus,slot.target[1].Get(),band);
        if (FAILED(hr)) return hr;
        slot.hasCoverage=band==DirectComposite::Band::Coverage;
        context->Flush();
        pending=index;
        ready.notify_one();
        return S_OK;
    }
};
} // namespace pvr
