#pragma once

#include "aadt_profile.hpp"
#include <algorithm>
#include <array>
#include <atomic>
#include <bit>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <optional>
#include <span>
#include <type_traits>

// Win64 packed-stereo profile. No OpenVR, encoder SDK, or Windows headers here.
namespace pvr1 {
using u32 = std::uint32_t;
using u64 = std::uint64_t;
using byte = std::uint8_t;
using Atomic = std::atomic_ref<u32>;
using Eyes = std::array<std::array<float, 11>, 2>;
using Values = std::array<float, 8>;  // xyz in metres, xyzw, IPD in metres

inline constexpr std::size_t max_hevc = 8 * 1024 * 1024;
inline constexpr std::size_t aux_bytes = 1920 * 888 * 2;
inline constexpr std::size_t trailer = 256 + max_hevc + 32;
inline constexpr std::size_t mapping_size = 256 + 7680 * 3552 * 4;
inline constexpr u32 xrf1 = 0x31465258; // Signed tangents, translation and xyzw, per eye
inline constexpr u32 magic = 0x31525650;    // PVR1
inline constexpr u32 profile = 0x36535650;  // PVS6 trailer, retained for PVS9

struct Pose {
    u64 tick_ms;
    u64 id;
    Values values;
};

struct Crop {
    u32 x, y;

    bool valid() const noexcept {
        return x <= 2880 && y <= 2664 && x % 36 == 0 && y % 36 == 0;
    }

    // VID4 carries a snapped centre in this session's reference space.
    constexpr bool validAadt(const aadt_profile::Profile& tier) const noexcept {
        return tier.validFocus(x) && tier.validFocus(y);
    }
};

struct Header {
    u32 magic, pose_seq;
    std::array<u32, 12> pose_words;
    u32 mbps, fps;
    u32 frame_seq, width, height, length;
    u64 pose_id, tick_ms;
    Values frame_pose;
    u32 mode, encode_us, ack, foveation;
    std::array<u32, 8> gaze; // seq, tick, ns low/high, world xyzw
    u64 focus_ns;
    Crop left;
    float tan_half;
    u32 binding;
    u32 quad_mode; // Per published frame: 0 stereo, 1 fixed quad, 2 gaze-driven quad.
    byte diagnostics[28];
    u64 published_qpc, copy_qpc, submit_qpc;
};

struct Projection {
    u32 tag;
    Eyes eyes;
};

inline constexpr u32 max_render_width = 7680, max_render_height = 7104;
inline constexpr u32 max_coded_eye_width = 3840, max_coded_eye_height = 3552;

// Written before the PVR1 magic, immutable for this session. A legacy
// producer sees a zero-filled extension. Keep it on the original profile.
struct VideoConfig {
    u32 render_width, render_height; // single eye
    u32 video_width, video_height;   // stereo HEVC, or one coded eye for VID4
    u32 inner_permille, outer_permille, preset, input_flags;

    constexpr bool dynamic() const noexcept { return inner_permille != outer_permille; }
    constexpr bool eyeTracking() const noexcept { return (input_flags & 1u) != 0; }
    constexpr bool openVrGaze() const noexcept { return (input_flags & 2u) != 0; }
    constexpr bool narrow() const noexcept { return (input_flags & 4u) != 0; }
    constexpr bool aadt() const noexcept { return (input_flags & 8u) != 0; }
    constexpr u32 codec() const noexcept { return aadt() ? input_flags>>4 : 1; }
    constexpr bool avc() const noexcept { return codec()==0; }
    constexpr bool av1() const noexcept { return codec()==2 || codec()==4 || codec()==7 || codec()==8; }
    constexpr bool tenBit() const noexcept { return (codec()>=3 && codec()<=5) || codec()==8; }
    constexpr bool planar() const noexcept { return codec()>=5; }
    constexpr aadt_profile::Profile tier() const noexcept {
        return aadt() ? aadt_profile::profile(render_width) : aadt_profile::Profile{};
    }

    constexpr bool valid() const noexcept {
        if (preset != 1 && preset != 3 && preset != 5) return false;
        if (aadt()) {
            const auto p=tier();
            return (input_flags & 15u)==11 && codec()<=8 && render_height == render_width
                && (planar()?p.planarCanvas(video_width,video_height):p.validCanvas(video_width,video_height))
                && inner_permille == 1000 && outer_permille == p.outer;
        }
        // Explicitly negotiated layout. The density fields identify the base
        // preset only. Its actual peripheral sampling step is six centre texels.
        if (narrow()) return input_flags == 7 && render_width == 7680 && render_height == 7104
            && video_width == 4448 && video_height == 2056
            && inner_permille == 1000 && outer_permille == 250;
        const bool density = (inner_permille == 1000 && outer_permille == 1000)
            || (inner_permille >= 750 && inner_permille <= 1000
                && outer_permille >= 250 && outer_permille <= 670);
        // Match VID1 exactly: quantize and cap each eye axis before forming SBS.
        const auto coded = [&](u32 axis, u32 limit) {
            const u32 weight = inner_permille + 3 * outer_permille;
            return std::min(limit, (axis * weight + 16000) / 32000 * 8);
        };
        return density && !(input_flags & ~3u) && (!openVrGaze() || eyeTracking())
            && render_width >= 960 && render_width <= max_render_width && render_width % 8 == 0
            && render_height >= 888 && render_height <= max_render_height && render_height % 8 == 0
            && video_width == 2 * coded(render_width, max_coded_eye_width)
            && video_height == coded(render_height, max_coded_eye_height);
    }
};

inline constexpr VideoConfig default_video{1920,1776,3840,1776,1000,1000,1,0};

// VID4 single-flight request, separate from the immutable startup layout.
// Publish the request/reply IDs last. frame_config_id belongs to frame_seq.
struct VideoControl {
    u32 capability; // bit 0: render size and rate, bit 1: preset and codec, bit 2: AV1, bits 3/4: HEVC/AV1 10-bit, bit 5: expanded planar modes
    u32 request_id, render_size, mbps;
    u32 reply_id, error;
    u32 frame_config_id;
    u32 preset, codec; // P1/P3/P5 and AVC=0/HEVC=1/AV1=2/HEVC10=3/AV110=4/planar HEVC10=5/HEVC8=6/AV1-8=7/AV1-10=8. Both zero retain current settings.

    constexpr std::optional<VideoConfig> requested(const VideoConfig& current) const noexcept {
        const auto tier=aadt_profile::profile(render_size);
        if (!current.aadt() || !tier.valid() || mbps<20 || mbps>1000 || codec>8) return {};
        const bool legacy=!preset && !codec;
        const bool square=current.video_height==current.video_width;
        const bool planar=legacy?current.planar():codec>=5;
        const VideoConfig next{render_size,render_size,planar?3*tier.width:tier.width,square?tier.width:tier.height,
                               1000,tier.outer,legacy?current.preset:preset,
                               legacy?current.input_flags:(11u | (codec<<4))};
        if (!next.valid()) return {};
        return next;
    }
};

struct Layout {
    Header header;
    byte hevc[max_hevc];
    std::array<u32, 2> arrival_words;
    byte padding[24];
    u32 command_seq, profile;
    byte reserved[216];
    byte live_depth;
    byte padding_to_request[31];
    Projection request;
    byte padding_to_right[4];
    Crop right;
    byte padding_to_receipt[8];
    Projection applied;
    u32 owner;
    byte controls[20];
    u32 focus_flags;
    u32 request_idr; // Host coalesces requests, NVENC consumes before submitting a picture.
    VideoConfig video;
    std::array<u32,14> previous_pose_words;
    VideoControl video_control;
    u32 quit_pid;
    u32 fusion_sources; // HMD reports the actual source, low byte left, next byte right.
    u32 overlay_band; // Host requests inverse SteamVR overlay coverage in the VID4 alpha band.
    u32 projection_request; // Host: 0 native, 1 B3110 calibrated direct rendering.
    u32 projection_mode; // Driver: 0 not ready, 1 native, 2 calibrated, 3 unavailable.
    // Driver activation only. Zero-filled mappings keep automatic selection.
    u32 encoder_request; // 0 auto, 1 NVENC, 2 AMF
    u32 encoder_active;  // selected backend after successful initialization
    u32 encoder_error;   // activation HRESULT, published on failure
    u32 headset_input; // XHI button bits 0..3, signed crown axis in bits 8..15.
    u32 aux_cap;  // Immutable host capability, zero for legacy readers.
    u32 opaque_seq; // Odd sequence for this constant RG8 frame, otherwise zero.
    u32 lab_control; // +660, atomic, low 8 bits flags, bits 8..15 gaze margin in quarter steps
    u32 reserved_664; // Keep the published frame event offsets stable.
    u32 event_pid, event_low, event_high; // immutable host event name, zero = disabled
    u32 event_ready; // producer receipt, 1 only when a signal handle is open
    u32 controller_buttons; // Two u16 click masks, left first. Bit 15 = physical input reported.
    u32 steamvr_scale; // Driver: effective global pixel scale (float bits), zero if unavailable.
    byte extensions[4096 - 692];
    byte aux[aux_bytes];
};

static_assert(std::endian::native == std::endian::little && sizeof(float) == 4);
static_assert(Atomic::is_always_lock_free && Atomic::required_alignment <= alignof(u32));
static_assert(std::is_trivial_v<Layout> && std::is_standard_layout_v<Layout>);
static_assert(sizeof(Pose) == 48 && offsetof(Pose, values) == 16 && sizeof(Crop) == 8);
static_assert(offsetof(Header, pose_seq) == 4 && offsetof(Header, pose_words) == 8);
static_assert(offsetof(Header, mbps) == 56 && offsetof(Header, fps) == 60);
static_assert(offsetof(Header, frame_seq) == 64 && offsetof(Header, length) == 76);
static_assert(offsetof(Header, pose_id) == 80 && offsetof(Header, tick_ms) == 88);
static_assert(offsetof(Header, frame_pose) == 96 && offsetof(Header, mode) == 128);
static_assert(offsetof(Header, encode_us) == 132 && offsetof(Header, ack) == 136);
static_assert(offsetof(Header, gaze) == 144 && sizeof(Header::gaze) == 32);
static_assert(offsetof(Header, foveation) == 140 && offsetof(Header, focus_ns) == 176);
static_assert(offsetof(Header, left) == 184 && offsetof(Header, tan_half) == 192);
static_assert(offsetof(Header, binding) == 196 && offsetof(Header, quad_mode) == 200);
static_assert(offsetof(Header, diagnostics) == 204 && offsetof(Header, published_qpc) == 232);
static_assert(offsetof(Header, copy_qpc) == 240 && offsetof(Header, submit_qpc) == 248);
static_assert(sizeof(Header) == 256 && offsetof(Layout, hevc) == 256);
static_assert(offsetof(Layout, arrival_words) == 256 + max_hevc);
static_assert(offsetof(Layout, profile) == trailer + 4);
static_assert(offsetof(Layout, live_depth) == trailer + 224);
static_assert(sizeof(Projection) == 92 && offsetof(Layout, request) == trailer + 256);
static_assert(offsetof(Layout, applied) == trailer + 368 && offsetof(Layout, owner) == trailer + 460);
static_assert(offsetof(Layout, right) == trailer + 352);
static_assert(offsetof(Layout, focus_flags) == trailer + 484);
static_assert(offsetof(Layout, request_idr) == trailer + 488);
static_assert(offsetof(Layout, video) == trailer + 492 && sizeof(VideoConfig) == 32);
static_assert(offsetof(Layout, previous_pose_words) == trailer + 524);
static_assert(offsetof(Layout, video_control) == trailer + 580 && sizeof(VideoControl) == 36);
static_assert(offsetof(Layout, quit_pid) == trailer + 616);
static_assert(offsetof(Layout, fusion_sources) == trailer + 620);
static_assert(offsetof(Layout, overlay_band) == trailer + 624);
static_assert(offsetof(Layout, projection_request) == trailer + 628);
static_assert(offsetof(Layout, projection_mode) == trailer + 632);
static_assert(offsetof(Layout, encoder_request) == trailer + 636 &&
              offsetof(Layout, encoder_active) == trailer + 640 &&
              offsetof(Layout, encoder_error) == trailer + 644);
static_assert(offsetof(VideoControl, request_id)==4 && offsetof(VideoControl, render_size)==8 &&
              offsetof(VideoControl, mbps)==12 && offsetof(VideoControl, reply_id)==16 &&
              offsetof(VideoControl, error)==20 && offsetof(VideoControl, frame_config_id)==24 &&
              offsetof(VideoControl, preset)==28 && offsetof(VideoControl, codec)==32);
static_assert(offsetof(Layout, aux) == trailer + 4096 && sizeof(Layout) <= mapping_size);
static_assert(offsetof(Layout, event_pid) == trailer + 668 && offsetof(Layout, event_ready) == trailer + 680);
static_assert(offsetof(Layout, controller_buttons) == trailer + 684);
static_assert(offsetof(Layout, steamvr_scale) == trailer + 688);
static_assert(offsetof(Layout, lab_control) == trailer + 660);
static_assert(offsetof(Layout, headset_input) == trailer + 648);
static_assert(offsetof(Layout, aux_cap) == trailer + 652 &&
              offsetof(Layout, opaque_seq) == trailer + 656);

inline constexpr u32 aux1 = 0x31585541; // AUX1, implicit RG8 {255, 0}

inline const VideoConfig& video_config(const Layout& slot) noexcept {
    return slot.video.render_width || slot.video.narrow() || slot.video.aadt() ? slot.video : default_video;
}

inline bool configured(Layout& slot) noexcept {
    auto& h = slot.header;
    return Atomic(h.magic).load(std::memory_order_acquire) == magic
        && h.mode == 1 && h.foveation == 2 && h.binding == 11 && slot.profile == profile
        && h.mbps > 0 && h.mbps <= 1000 && (h.fps == 45 || h.fps == 90)
        && (!video_config(slot).aadt() || (h.mbps >= 20 && h.fps == 90))
        && h.tan_half >= 1.0f && h.tan_half <= 2.5f && video_config(slot).valid();
}

inline bool valid_eyes(const Eyes& eyes) noexcept {
    const double separation = static_cast<double>(eyes[1][4]) - eyes[0][4];
    if (!(separation >= .04 - 1e-8 && separation <= .09 + 1e-8)) return false;
    for (const auto& e : eyes) {
        for (float v : {-e[0], e[1], e[2], -e[3]})
            if (!(v >= .05f && v <= 5.f)) return false;
        for (float v : {e[4], e[5], e[6]})
            if (!(std::abs(v) <= .2f)) return false;
        const float norm = e[7]*e[7] + e[8]*e[8] + e[9]*e[9] + e[10]*e[10];
        if (!(norm >= .99f && norm <= 1.01f)) return false;
    }
    return true;
}

// The native display calibration stays immutable for this mapping. An
// optional PC render camera is derived from it and reported separately.
inline std::optional<Eyes> requested_optics(Layout& slot) noexcept {
    if (Atomic(slot.request.tag).load(std::memory_order_acquire) != xrf1
        || !valid_eyes(slot.request.eyes)) return {};
    return slot.request.eyes;
}

inline bool report_optics(Layout& slot, const Eyes& eyes, u32 pid) noexcept {
    auto tag = Atomic(slot.applied.tag);
    if (tag.load(std::memory_order_acquire) != 0 || pid == 0 || !valid_eyes(eyes)) return false;
    slot.applied.eyes = eyes;
    slot.owner = pid;
    tag.store(xrf1, std::memory_order_release);
    return true;
}

struct Sample {
    Pose pose;
    u64 arrival_qpc;
};

inline bool valid_pose(const Values& v) noexcept {
    const auto norm = v[3]*v[3] + v[4]*v[4] + v[5]*v[5] + v[6]*v[6];
    return std::abs(v[0]) <= 10000 && std::abs(v[1]) <= 10000 && std::abs(v[2]) <= 10000
        && norm >= .999f && norm <= 1.001f && v[7] >= .045f && v[7] <= .085f;
}

// One nonblocking seqlock attempt. Every data word is atomic as well, so
// crossing a concurrent pose update cannot cause a data race.
inline std::optional<Sample> read_pose(Layout& slot, Sample* previous=nullptr) noexcept {
    auto& h = slot.header;
    if (previous) *previous={};
    const auto before = Atomic(h.pose_seq).load(std::memory_order_acquire);
    if (before & 1u) return {};
    std::array<u32, 12> words;
    for (std::size_t i = 0; i < words.size(); ++i)
        words[i] = Atomic(h.pose_words[i]).load(std::memory_order_acquire);
    const auto lo = Atomic(slot.arrival_words[0]).load(std::memory_order_acquire);
    const auto hi = Atomic(slot.arrival_words[1]).load(std::memory_order_acquire);
    std::array<u32,14> old;
    if (previous) {
        for (std::size_t i=0;i<old.size();++i)
            old[i]=Atomic(slot.previous_pose_words[i]).load(std::memory_order_acquire);
    }
    if (before != Atomic(h.pose_seq).load(std::memory_order_acquire)) return {};
    const auto pose = std::bit_cast<Pose>(words);
    if (!pose.tick_ms || pose.id == 0 || pose.id > INT64_MAX || !valid_pose(pose.values)) return {};
    if (previous) {
        const auto preceding=std::bit_cast<Sample>(old);
        if (preceding.pose.tick_ms && preceding.pose.tick_ms<=pose.tick_ms &&
            preceding.pose.id && preceding.pose.id==pose.id-1 && valid_pose(preceding.pose.values))
            *previous=preceding;
    }
    return Sample{pose, lo | (static_cast<u64>(hi) << 32)};
}

inline bool fresh(const Sample& sample, u64 now) noexcept {
    return sample.pose.tick_ms <= now && now - sample.pose.tick_ms <= 250;
}

struct Picture {
    Pose pose;
    std::span<const byte> hevc;
    std::span<const byte> aux;
    Crop left{1440, 1332}, right{1440, 1332};
    u64 focus_ns{};
    u32 focus_flags{};
    bool live_depth{};
    u32 encode_us{};
    u64 published_qpc{}, copy_qpc{}, submit_qpc{};
    u32 quad_mode{};
    bool opaque_aux{}; // Mutually exclusive with an explicit plane and depth.
};

enum class Result { published, busy, invalid };

// VID4 reuses the payload slot for left AU | right AU | little-endian left size.
inline bool video_pair(std::span<const byte> data,bool av1) noexcept {
    if (data.size()<14 || data.size()>max_hevc) return false;
    u32 left;
    std::memcpy(&left,data.data()+data.size()-4,4);
    // The host validates individual OBU sizes and keyframe headers.
    auto prefix=[av1](const byte* s) {
        if (av1) return (s[0] & 0x83)==2;
        return !s[0] && !s[1] && (s[2]==1 || (!s[2] && s[3]==1));
    };
    return left>=5 && left<=data.size()-9 && prefix(data.data()) && prefix(data.data()+left);
}

inline bool writable(Layout& slot) noexcept {
    auto& h = slot.header;
    const auto seq = Atomic(h.frame_seq).load(std::memory_order_relaxed);
    return !(seq & 1u) && Atomic(h.ack).load(std::memory_order_acquire) == seq;
}

// Must be called by exactly one producer. The caller retains its buffers on
// busy; complete device map/lock operations before entering this function.
inline Result try_publish(Layout& slot, const Picture& frame, u64 tick_ms,
                          const VideoConfig& video,u32 config_id) noexcept {
    if (!writable(slot)) return Result::busy;
    if (video.aadt()) {
        const auto tier=video.tier();
        if (!frame.left.validAadt(tier) || !frame.right.validAadt(tier) || !video_pair(frame.hevc,video.av1())
            || frame.focus_flags || frame.live_depth) return Result::invalid;
    } else if (!frame.left.valid() || !frame.right.valid()) return Result::invalid;
    if (frame.opaque_aux ? (!frame.aux.empty() || frame.live_depth || slot.aux_cap != aux1)
                         : frame.aux.size() != aux_bytes) return Result::invalid;
    if (frame.hevc.empty() || frame.hevc.size() > max_hevc
        || !valid_pose(frame.pose.values)
        || frame.pose.id == 0 || frame.pose.id > INT64_MAX || frame.encode_us > INT32_MAX
        || (frame.focus_flags & 1u && frame.focus_ns) || frame.focus_ns > INT64_MAX
        || (video.narrow() && (frame.quad_mode || (frame.focus_flags & 1u)))
        || (frame.quad_mode && ((frame.focus_flags & 1u) || frame.quad_mode != (frame.focus_ns ? 2u : 1u)))
        || frame.focus_flags > 3 || !tick_ms) return Result::invalid;
    auto& h = slot.header;
    const auto seq = Atomic(h.frame_seq).load(std::memory_order_relaxed);
    Atomic(h.frame_seq).exchange(seq + 1u, std::memory_order_acq_rel);
    h.width = video.video_width;
    h.height = video.video_height;
    h.length = static_cast<u32>(frame.hevc.size());
    h.pose_id = frame.pose.id;
    h.tick_ms = tick_ms;
    h.frame_pose = frame.pose.values;
    h.encode_us = frame.encode_us;
    h.published_qpc = frame.published_qpc;
    h.copy_qpc = frame.copy_qpc;
    h.submit_qpc = frame.submit_qpc;
    h.left = frame.left;
    slot.right = frame.right;
    slot.video_control.frame_config_id = config_id;
    h.focus_ns = frame.focus_ns;
    h.quad_mode = frame.quad_mode;
    slot.focus_flags = frame.focus_flags;
    slot.live_depth = frame.live_depth ? 1 : 0;
    std::memcpy(slot.hevc, frame.hevc.data(), frame.hevc.size());
    // Tie the marker to the publication including wrap through frame_seq == 0.
    slot.opaque_seq = frame.opaque_aux ? seq + 1u : 0u;
    if (!frame.opaque_aux) std::memcpy(slot.aux, frame.aux.data(), aux_bytes);
    Atomic(h.frame_seq).store(seq + 2u, std::memory_order_release);
    return Result::published;
}

inline Result try_publish(Layout& slot, const Picture& frame, u64 tick_ms) noexcept {
    return try_publish(slot,frame,tick_ms,video_config(slot),0);
}
}  // namespace pvr1
