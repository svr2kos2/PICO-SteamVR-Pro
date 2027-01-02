#pragma once
#include "direct_pose.h"
#include "lab.h"
#include "direct_composite.h"
#ifdef PSVRP_ALPHA_PROBE
#include "alpha_probe.h"
#endif
#include <d3d10.h>
#include <dxgi1_2.h>
#include "nvenc.h"
#include "amf_encoder.h"
#include <variant>
#include <condition_variable>
#include <functional>
#include <memory>
#include <thread>

namespace pvr {
using Steady = std::chrono::steady_clock;

struct Submission {
    PublishedPose source;
    uint64_t copyQpc{};
    Steady::time_point start;
    Focus focus;
    uint32_t flags;
    bool quad,systemOnly;

    // Only the newest pending surface can reach this check. A dashboard
    // handoff may itself take more than a refresh interval. Never starve
    // video when every draw is slow, or bypass currentSource's pose gate.
    bool timely(Steady::time_point now,Steady::time_point lastOutput,uint32_t fps) const {
        using namespace std::chrono;
        if(systemOnly || now-lastOutput>=milliseconds(100))
            return now-start<=milliseconds(100);
        return now-start<=microseconds(1000000/fps);
    }
};

enum class Backend : uint32_t { Auto, Nvenc, Amf };

constexpr Backend hardwareBackend(UINT vendor) {
    switch (vendor) {
    case 0x10de: return Backend::Nvenc;
    case 0x1002: return Backend::Amf;
    default: return Backend::Auto; // no supported hardware backend
    }
}

class Encoder {
    std::variant<NvEncoder,AmfEncoder> impl;
public:
    void start(Backend backend,ID3D11Device* device,ID3D11Texture2D* first,ID3D11Texture2D* second,
               uint32_t fps,uint32_t mbps,const pvr1::VideoConfig& config) {
        if (backend==Backend::Amf) impl.emplace<AmfEncoder>();
        else if (backend!=Backend::Nvenc) throw E_INVALIDARG;
        std::visit([&](auto& e){ e.start(device,first,second,fps,mbps,config); },impl);
    }
    uint32_t extraCodecs() const {
        const auto nv=std::get_if<NvEncoder>(&impl);
        if (!nv) return 0;
        const bool av1=nv->supportsAv1();
        return 32u | (av1?4u:0u) | (nv->supportsTenBit(NV_ENC_CODEC_HEVC_GUID)?8u:0u) |
            (av1 && nv->supportsTenBit(NV_ENC_CODEC_AV1_GUID)?16u:0u);
    }
    void changePairedRate(uint32_t rate) {
        std::visit([&](auto& e){ e.changePairedRate(rate); },impl);
    }
    void submit(int slot,uint32_t frame,bool idr) {
        std::visit([&](auto& e){ e.submit(slot,frame,idr); },impl);
    }
    std::span<const uint8_t> finish(std::unique_lock<std::mutex>& lock,uint32_t frame) {
        return std::visit([&](auto& e){ return e.finish(lock,frame); },impl);
    }
    void release() { std::visit([](auto& e){ e.release(); },impl); }
};

// The immediate context and the encoder session share one lock. While the encoder owns a
// surface the compositor may replace only the other (not yet submitted) one.
class DirectVideo {
    struct Slot {
        ComPtr<ID3D11Texture2D> target[2];
        bool hasCoverage=false;
        Submission timing{};
    };
    using Slots=std::array<Slot,2>;
    Slots slots;
#ifdef PSVRP_ALPHA_PROBE
    AlphaProbe alphaProbe;
#endif
    std::mutex device;
    std::condition_variable ready;
    std::thread worker;
    std::atomic<bool> quitting{true};
    int active=-1, pending=-1;
    HRESULT failure=S_OK;
    pvr1::Layout *channel=nullptr;
    pvr1::FrameEvent wakeHost;
    std::function<PublishedPose()> readPose;
    ComPtr<ID3D11Device> dev;
    ComPtr<ID3D11DeviceContext> context;
    std::vector<uint8_t> opaquePlane;
    std::unique_ptr<Encoder[]> encoder;
    std::vector<uint8_t> joined;
    static constexpr unsigned streams=2;
    uint32_t frame=0;
    pvr1::VideoConfig config{};
    uint32_t mbps=0,configId=0;
    std::atomic<uint32_t> renderSide{0};
    // Optional mirror in the OpenXR mapping. The device mutex serializes
    // binding with reconfiguration. The mapping outlives the worker.
    uint32_t* sharedRenderSide{};

    Backend backend=Backend::Auto;

    // Create the compositor and the entire encoder pair on one adapter. An
    // explicit selection must never silently switch vendors. Auto tries
    // NVIDIA first to preserve the existing path on systems with an AMD APU.
    void openAdapter(Backend requested) {
        if (requested>Backend::Amf) throw E_INVALIDARG;
        ComPtr<IDXGIFactory1> factory;
        auto hr=CreateDXGIFactory1(IID_PPV_ARGS(&factory));
        if (FAILED(hr)) throw hr;
        struct Candidate { ComPtr<IDXGIAdapter1> adapter; Backend kind; SIZE_T memory; };
        std::vector<Candidate> devices;
        for (unsigned i=0;; ++i) {
            ComPtr<IDXGIAdapter1> adapter;
            hr=factory->EnumAdapters1(i,&adapter);
            if (hr==DXGI_ERROR_NOT_FOUND) break;
            if (FAILED(hr)) throw hr;
            DXGI_ADAPTER_DESC1 d{};
            if (FAILED(adapter->GetDesc1(&d)) || (d.Flags&DXGI_ADAPTER_FLAG_SOFTWARE)) continue;
            auto kind=hardwareBackend(d.VendorId);
            if (kind!=Backend::Auto && (requested==Backend::Auto || kind==requested))
                devices.push_back({adapter,kind,d.DedicatedVideoMemory});
        }
        std::stable_sort(devices.begin(),devices.end(),[](auto& a,auto& b) {
            return a.kind!=b.kind ? a.kind<b.kind : a.memory>b.memory;
        });
        HRESULT firstError=DXGI_ERROR_NOT_FOUND;
        for (auto& candidate:devices) {
            backend=candidate.kind;
            try {
                hr=D3D11CreateDevice(candidate.adapter.Get(),D3D_DRIVER_TYPE_UNKNOWN,nullptr,
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,nullptr,0,D3D11_SDK_VERSION,&dev,nullptr,&context);
                if (FAILED(hr)) throw hr;
                ComPtr<ID3D10Multithread> protection;
                if (FAILED(hr=dev.As(&protection))) throw hr;
                protection->SetMultithreadProtected(TRUE);
                slots=makeTargets(config);
                initializeEncoder();
                return;
            } catch (HRESULT error) {
                if (firstError==DXGI_ERROR_NOT_FOUND) firstError=error;
                encoder.reset();
                slots={};
                context.Reset();
                dev.Reset();
            }
        }
        throw firstError;
    }

    Slots makeTargets(const pvr1::VideoConfig& layout) {
        D3D11_TEXTURE2D_DESC d{};
        d.Width=layout.video_width; d.Height=layout.video_height;
        d.MipLevels=d.ArraySize=d.SampleDesc.Count=1;
        d.Format=layout.tenBit()?DXGI_FORMAT_R10G10B10A2_UNORM:DXGI_FORMAT_R8G8B8A8_UNORM;
        d.BindFlags=D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
        // The colour viewport is identical on both canvases. Only the
        // tall canvas has storage for a separate alpha band.
        std::vector<uint32_t> canvas;
        {
            canvas.resize(d.Width*d.Height,layout.tenBit()?0xc0000000u:0xff000000u);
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
            const auto hr=dev->CreateTexture2D(&d,&initial,&s.target[i]);
            if (FAILED(hr)) throw hr;
        }
        return next;
    }

    std::unique_ptr<Encoder[]> makeEncoders(const Slots& targets,uint32_t rate,
                                            const pvr1::VideoConfig& layout) {
        auto next=std::make_unique<Encoder[]>(streams);
        for (unsigned i=0;i<streams;++i)
            next[i].start(backend,dev.Get(),targets[0].target[i].Get(),targets[1].target[i].Get(),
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
        const bool resize=next.render_width!=config.render_width || next.tenBit()!=config.tenBit()
            || next.planar()!=config.planar();
        if (resize || next.preset!=config.preset || next.input_flags!=config.input_flags) {
            guard.unlock();
            try {
                // If the canvas and precision stay the same, these
                // texture handles stay put while Present draws the next pair.
                Slots targets;
                if (resize) targets=makeTargets(next);
                auto pair=makeEncoders(resize?targets:slots,rate,next);
                guard.lock();
                encoder.swap(pair);
                if (resize) {
                    // Never submit a pending frame from the old pixel layout.
                    pending=-1;
                    slots.swap(targets);
                    renderSide.store(next.render_width);
                }
                frame=0;
                config=next;
                // Retiring AMF contexts can wait for the GPU. The old
                // sessions must release their surfaces before the targets.
                guard.unlock();
                pair.reset();
                targets={};
                guard.lock();
            } catch (...) {
                if (!guard.owns_lock()) guard.lock();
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
        if (!(pvr1::Atomic(ctl.capability).load(std::memory_order_acquire)&1u)) return;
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
        const bool idr=recover || frame%aadtGop==0;
        const auto submitQpc=qpcNow();
        // Dispatch both sessions before waiting on either eye. No partial
        // access unit is published. A failure restarts the pair together.
        for (unsigned i=0;i<streams;++i) encoder[i].submit(active,frame,idr);
        auto payload=encoder[0].finish(guard,frame);
        {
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
        // This producer owns the constant RG8 plane; inverse overlay
        // coverage is separately encoded in the video alpha band.
        pvr1::Picture packet{sample.source.packet(),payload,{}};
        if (channel->aux_cap==pvr1::aux1 && pvr::lab::enabled(pvr::lab::BufferPool))
            packet.opaque_aux=true;
        else
            packet.aux=opaquePlane;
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
        else if (pvr::lab::enabled(pvr::lab::Scheduling))
            wakeHost.notify(*channel);
        ++frame;
        for (unsigned i=0;i<streams;++i) encoder[i].release();
    }

    void run() {
        std::unique_lock guard(device);
        auto lastOutput=Steady::now();
        while (!quitting.load()) {
            const auto wake=[this] { return pending>=0 || quitting.load(); };
            ready.wait_for(guard,std::chrono::milliseconds(5),wake);
            if (quitting.load()) break;
            // Poll ACK on the worker only. No new access unit is made until
            // the prior one has been consumed, so the prediction chain holds.
            if (!pvr1::writable(*channel)) {
                ready.wait_for(guard,std::chrono::milliseconds(1));
                continue;
            }
            // Do not age out a fresh drawing solely because opening the new
            // encoder sessions took longer than one display interval.
            const auto now=Steady::now();
            handleRequest(guard);
            if (pending<0 || quitting.load()) continue;
            active=std::exchange(pending,-1);
            const auto &s=slots[active].timing;
            try {
                if (s.timely(now,lastOutput,channel->header.fps) && accepts(s.source)) {
                    if (!encoder) initializeEncoder();
                    encode(guard,s);
                    lastOutput=Steady::now();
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
        pvr1::Atomic(slot.encoder_active).store(0);
        pvr1::Atomic(slot.encoder_error).store(0);

        // Reactivation in the same mapping retains the last accepted
        // configuration. A newly created mapping always has a zero reply.
        if (!configId || !pvr1::Atomic(slot.video_control.reply_id).load()) {
            config=pvr1::video_config(slot);
            mbps=slot.header.mbps;
            configId=0;
        }
        try {
            openAdapter(static_cast<Backend>(pvr1::Atomic(slot.encoder_request).load()));
            renderSide.store(config.render_width);
            // A constant valid RG8 plane avoids GPU readback in opaque mode.
            opaquePlane.resize(pvr1::aux_bytes);
            for (size_t i=0; i<opaquePlane.size(); i+=2) opaquePlane[i]=255;
            quitting=false;
            wakeHost.open(slot);
            const auto extra=encoder[0].extraCodecs();
            worker=std::thread(&DirectVideo::run,this);
            if (extra) pvr1::Atomic(slot.video_control.capability).store(extra,std::memory_order_release);
            pvr1::Atomic(slot.encoder_active).store(uint32_t(backend),std::memory_order_release);
        } catch (HRESULT error) {
            pvr1::Atomic(slot.encoder_error).store(uint32_t(error),std::memory_order_release);
            return error;
        } catch (...) {
            pvr1::Atomic(slot.encoder_error).store(uint32_t(E_FAIL),std::memory_order_release);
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
#ifdef PSVRP_ALPHA_PROBE
        alphaProbe={};
#endif
        sharedRenderSide=nullptr;
        renderSide.store(0);
        active=pending=-1;
        failure=S_OK;
        context.Reset();
        dev.Reset();
        if (channel) wakeHost.close(*channel);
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
        composite.selectTier(config);
        const int index=active==0 ? 1 : 0;
        pending=-1;
        Slot &slot=slots[index];
        // Capture once while this backbuffer is exclusively owned. Only
        // this snapshot crosses the the encoder wait, even if a newer gaze arrives.
        // A game may keep its swapchains across live VID4 switches. Snap
        // its render-time gaze only after selecting this slot's active tier.
        const bool quad=!layers.empty() && layers.front().quad;
        const Focus focus=composite.snapshot(channel->header,source,source.epoch,layers.empty()?nullptr:&layers.front());
        slot.timing={source,qpcNow(),Steady::now(),focus,0u,quad,
                     layers.size()==1 && layers.front().systemOnly};
        // The band is part of each encoder surface. Clear each reused slot
        // once when overlays disappear, the setting changes or a peer leaves.
        const bool requested=config.video_height!=config.video_width &&
            pvr1::Atomic(channel->overlay_band).load(std::memory_order_acquire)==1;
        const auto band=DirectComposite::selectBand(layers,requested,slot.hasCoverage);
        auto hr=composite.draw(context.Get(),layers,slot.target[0].Get(),slot.timing.focus,slot.target[1].Get(),band);
        if (FAILED(hr)) return hr;
        slot.hasCoverage=band==DirectComposite::Band::Coverage;
#ifdef PSVRP_ALPHA_PROBE
        alphaProbe.tick(context.Get(),slot.target[0].Get(),slot.target[1].Get(),config.tier().color,
                        slot.timing.systemOnly && slot.hasCoverage,GetTickCount64(),
                        [](const char* line){ vr::VRDriverLog()->Log(line); });
#endif
        context->Flush();
        pending=index;
        ready.notify_one();
        return S_OK;
    }
};
} // namespace pvr
