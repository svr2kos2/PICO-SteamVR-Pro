//! Byte offsets are measured from "PVR1", including the 256-byte header.
//! See native/include/pvr1.hpp for the independently checked C++ layout.
use crate::{AUX_BYTES, Config, Error, Frame, MAX_HEVC};
use psvrp_protocol::{AadtProfile, Codec, legend};
use std::sync::atomic::{
    AtomicU32,
    Ordering::{Acquire, Relaxed, Release},
};

const POSE_SEQ: usize = 4;
const EYE_SEQ: usize = 144;
const FRAME_SEQ: usize = 64;
const ACK: usize = 136;
const HEVC: usize = 256;
const ARRIVAL: usize = HEVC + MAX_HEVC;
const TRAILER: usize = ARRIVAL + 32;
const XRF1: u32 = u32::from_le_bytes(*b"XRF1");
const REQUEST: usize = TRAILER + 256;
const APPLIED: usize = TRAILER + 368;
const OWNER: usize = TRAILER + 460;
const RIGHT: usize = TRAILER + 352;
const FLAGS: usize = TRAILER + 484;
const REQUEST_IDR: usize = TRAILER + 488;
const VIDEO: usize = TRAILER + 492;
// Optional VID4 extension, owned by the POS1 writer under the same seqlock.
const PREVIOUS_POSE: usize = TRAILER + 524;
// The initial VIDEO record stays immutable. One in-flight request per mapping.
const VIDEO_CAP: usize = TRAILER + 580;
const VIDEO_REQUEST: usize = TRAILER + 584;
const VIDEO_RENDER: usize = TRAILER + 588;
const VIDEO_MBPS: usize = TRAILER + 592;
const VIDEO_REPLY: usize = TRAILER + 596;
const VIDEO_ERROR: usize = TRAILER + 600;
const FRAME_CONFIG: usize = TRAILER + 604;
const VIDEO_PRESET: usize = TRAILER + 608;
const VIDEO_CODEC: usize = TRAILER + 612;
const QUIT_PID: usize = TRAILER + 616;
const FUSION_SOURCES: usize = TRAILER + 620;
const CONTROLLER_BUTTONS: usize = TRAILER + 684;
const STEAMVR_SCALE: usize = TRAILER + 688;
const OVERLAY_BAND: usize = TRAILER + 624;
const PROJECTION_REQUEST: usize = TRAILER + 628;
const PROJECTION_MODE: usize = TRAILER + 632;
const ENCODER_REQUEST: usize = TRAILER + 636;
const ENCODER_ACTIVE: usize = TRAILER + 640;
const ENCODER_ERROR: usize = TRAILER + 644;
const HEADSET_INPUT: usize = TRAILER + 648;
const AUX_CAP: usize = TRAILER + 652;
const OPAQUE_SEQ: usize = TRAILER + 656;
const AUX1: u32 = u32::from_le_bytes(*b"AUX1");
const AUX: usize = TRAILER + 4096;
// Preserve the full native-sized mapping expected by the driver, even though
// the packed path uses only the prefix through the end of the RG8 plane.
pub(super) const MAPPING_SIZE: usize = HEVC + 7680 * 3552 * 4;
const USED: usize = AUX + AUX_BYTES;
const _: () = assert!(USED <= MAPPING_SIZE && USED.is_multiple_of(4));

/// The pose cells are atomic even while copying a potentially torn pose.
/// The two frame payloads are copied in bulk *only* under slot ownership.
#[derive(Clone, Copy)]
pub(super) struct Shared<'a>(&'a [AtomicU32]);

impl<'a> Shared<'a> {
    /// # Safety
    /// The region must be aligned, initialized, writable and valid for at least
    /// USED bytes for 'a. Requires the single-writer protocol of pvr1.hpp.
    pub(super) unsafe fn from_ptr(ptr: *mut u32) -> Self {
        // SAFETY: requirements above. AtomicU32 has u32 layout on Win64.
        Self(unsafe { std::slice::from_raw_parts(ptr.cast(), USED / 4) })
    }

    fn word(self, at: usize) -> &'a AtomicU32 {
        debug_assert_eq!(at % 4, 0);
        &self.0[at / 4]
    }

    fn get(self, at: usize) -> u32 {
        self.word(at).load(Relaxed)
    }

    fn wide(self, at: usize) -> u64 {
        u64::from(self.get(at)) | (u64::from(self.get(at + 4)) << 32)
    }

    pub(super) fn fusion_sources(self) -> [u8; 2] {
        // One driver publication carries both sides. Upper bytes are reserved.
        let [left, right, ..] = self.word(FUSION_SOURCES).load(Acquire).to_le_bytes();
        [left, right]
    }

    pub(super) fn controller_buttons(self) -> [Option<u16>; 2] {
        let word = self.word(CONTROLLER_BUTTONS).load(Acquire);
        [word as u16, (word >> 16) as u16].map(|mask| (mask & 0x8000 != 0).then_some(mask & 0x7ff))
    }

    pub(super) fn set_overlay(self, enabled: bool) {
        self.word(OVERLAY_BAND).store(u32::from(enabled), Release);
    }

    pub(super) fn steamvr_scale(self) -> Option<f32> {
        let scale = f32::from_bits(self.word(STEAMVR_SCALE).load(Acquire));
        (scale.is_finite() && scale > 0.0).then_some(scale)
    }

    // Written once before Reader publishes the mapping magic.
    pub(super) fn advertise_event(self, pid: u32, nonce: u64) {
        self.word(TRAILER + 668).store(pid, Relaxed);
        self.word(TRAILER + 672).store(nonce as u32, Relaxed);
        self.word(TRAILER + 676)
            .store((nonce >> 32) as u32, Relaxed);
    }

    pub(super) fn frame_event_ready(self) -> bool {
        self.word(TRAILER + 680).load(Acquire) == 1
    }

    pub(super) fn lab_control(self, control: u32) {
        self.word(TRAILER + 660).store(control, Release);
    }

    pub(super) fn headset_input(self, held: u8, turn: i8) {
        let word = u32::from_le_bytes([held & 15, turn as u8, 0, 0]);
        self.word(HEADSET_INPUT).store(word, Release);
    }

    pub(super) fn set_projection_correction(self, calibrated: bool) {
        self.word(PROJECTION_REQUEST)
            .store(u32::from(calibrated), Release);
    }

    pub(super) fn projection_mode(self) -> u32 {
        self.word(PROJECTION_MODE).load(Acquire)
    }

    pub(super) fn set_encoder(self, backend: u32) {
        self.word(ENCODER_REQUEST).store(backend, Release);
    }

    pub(super) fn encoder_status(self) -> Result<u32, u32> {
        match self.word(ENCODER_ERROR).load(Acquire) {
            0 => Ok(self.word(ENCODER_ACTIVE).load(Acquire)),
            hr => Err(hr),
        }
    }

    fn copy(self, at: usize, len: usize) -> Vec<u8> {
        assert!(at <= USED && len <= USED - at);
        let mut out = Vec::<u8>::with_capacity(len);
        // SAFETY: in bounds by the check above, initialized, disjoint from
        // out. The producer cannot reuse the slot until the release ACK.
        unsafe {
            std::ptr::copy_nonoverlapping(
                self.0.as_ptr().cast::<u8>().add(at),
                out.as_mut_ptr(),
                len,
            );
            out.set_len(len);
        }
        out
    }

    pub(super) fn set_optics(self, eyes: [[f32; 11]; 2]) -> Result<(), Error> {
        if self.word(REQUEST).load(Acquire) != 0 {
            return Err(Error::OpticsAlreadySet);
        }
        if !valid_eyes(&eyes) {
            return Err(Error::InvalidOptics);
        }
        for (i, v) in eyes.iter().flatten().enumerate() {
            self.word(REQUEST + 4 + i * 4).store(v.to_bits(), Relaxed);
        }
        self.word(REQUEST).store(XRF1, Release);
        Ok(())
    }

    pub(super) fn applied_optics(self) -> Option<(u32, [[f32; 11]; 2])> {
        // Immutable per mapping. Producer publishes the tag after both eyes and PID.
        if self.word(APPLIED).load(Acquire) != XRF1 {
            return None;
        }
        let pid = self.get(OWNER);
        let eyes = std::array::from_fn(|eye| {
            std::array::from_fn(|i| f32::from_bits(self.get(APPLIED + 4 + (eye * 11 + i) * 4)))
        });
        (pid != 0 && valid_eyes(&eyes)).then_some((pid, eyes))
    }

    pub(super) fn publish_pose(
        self,
        id: u64,
        pose: [f32; 8],
        now: u64,
        arrival: u64,
    ) -> Result<(), Error> {
        check_pose(id, &pose)?;
        self.write_pose(id, pose, now, arrival);
        Ok(())
    }

    fn write_pose(self, id: u64, pose: [f32; 8], now: u64, arrival: u64) {
        let seq = self.word(POSE_SEQ);
        let odd = seq.load(Relaxed) | 1;
        seq.store(odd, Release);
        if self.get(VIDEO + 28) & 8 != 0 {
            // Give the driver the preceding sample even if two reports arrived
            // between refreshes. Never carry across a host/session reset.
            let consecutive = id > 1 && self.wide(16) == id - 1;
            for i in 0..14 {
                let src = if i < 12 {
                    8 + 4 * i
                } else {
                    ARRIVAL + 4 * (i - 12)
                };
                let data = if consecutive { self.get(src) } else { 0 };
                self.word(PREVIOUS_POSE + i * 4).store(data, Release);
            }
        }
        // Each word is released separately. If a reader observes any new word
        // via acquire, it must also see the odd (or later) generation on recheck.
        for (at, value) in [(8, now), (16, id), (ARRIVAL, arrival)] {
            self.word(at).store(value as u32, Release);
            self.word(at + 4).store((value >> 32) as u32, Release);
        }
        for (i, value) in pose.iter().enumerate() {
            self.word(24 + i * 4).store(value.to_bits(), Release);
        }
        seq.store(odd.wrapping_add(1), Release);
    }

    pub(super) fn request_shutdown(self, pid: u32) -> bool {
        if pid == 0 || self.word(APPLIED).load(Acquire) != XRF1 || self.get(OWNER) != pid {
            return false;
        }
        self.word(QUIT_PID).store(pid, Release);
        true
    }

    pub(super) fn request_idr(self) {
        self.word(REQUEST_IDR).store(1, Release);
    }

    pub(super) fn write_gaze(self, ns: u64, rotation: [f32; 4], tick_ms: u32) {
        let seq = self.word(EYE_SEQ);
        let odd = seq.load(Relaxed) | 1;
        seq.store(odd, Release);
        for (i, v) in [tick_ms, ns as u32, (ns >> 32) as u32]
            .into_iter()
            .chain(rotation.map(f32::to_bits))
            .enumerate()
        {
            self.word(EYE_SEQ + 4 + i * 4).store(v, Release);
        }
        seq.store(odd.wrapping_add(1), Release);
    }

    fn snapshot(
        self,
        seq: u32,
        start_ms: u64,
        now_ms: u64,
        coded: [u32; 2],
        aadt: Option<AadtProfile>,
    ) -> Result<Option<Frame>, Error> {
        let tick_ms = self.wide(88);
        if tick_ms < start_ms || tick_ms > now_ms || now_ms - tick_ms > 250 {
            return Ok(None);
        }
        let len = self.get(76) as usize;
        let check_focus = |eye| match aadt {
            Some(profile) => profile.valid_focus(eye),
            None => valid_crop(eye),
        };
        let left = [self.get(184), self.get(188)];
        let right = [self.get(RIGHT), self.get(RIGHT + 4)];
        let focus_flags = self.get(FLAGS);
        let focus_ns = self.wide(176);
        let quad_mode = self.get(200);
        let depth = self.get(TRAILER + 224) & 0xff;
        // Only the exact marker for this publication can bypass the slot.
        // Older producers never write the marker. Their RG8 is always copied.
        let opaque = self.get(OPAQUE_SEQ) == seq.wrapping_sub(1);
        if (opaque && (depth != 0 || self.get(AUX_CAP) != AUX1))
            || [self.get(68), self.get(72)] != coded
            || !(1..=MAX_HEVC).contains(&len)
            || !check_focus(left)
            || !check_focus(right)
            || (aadt.is_some() && (focus_flags != 0 || depth != 0))
            // A matched inset is fixed (1) or gaze-driven (2). Stereo (0)
            // can still use eye-tracked AADT without a Quad Views source.
            || (quad_mode != 0
                && (focus_flags & 1 != 0 || quad_mode != 1 + u32::from(focus_ns != 0)))
            || focus_flags & !3 != 0
            || focus_ns > i64::MAX as u64
            || (focus_flags & 1 != 0 && focus_ns != 0)
            || self.get(132) > i32::MAX as u32
            || depth > 1
        {
            return Err(Error::InvalidFrame);
        }
        let pose = std::array::from_fn(|i| f32::from_bits(self.get(96 + 4 * i)));
        let pose_id = self.wide(80);
        check_pose(pose_id, &pose)?;
        Ok(Some(Frame {
            seq,
            pose_id,
            pose,
            tick_ms,
            encode_us: self.get(132),
            quad_mode,
            published_qpc: self.wide(232),
            copy_qpc: self.wide(240),
            submit_qpc: self.wide(248),
            focus_ns,
            left,
            right,
            focus_flags,
            live_depth: depth == 1,
            keyframe: false,
            hevc: self.copy(HEVC, len),
            aux: if opaque {
                psvrp_protocol::Frame::opaque_aux()
            } else {
                self.copy(AUX, AUX_BYTES).into()
            },
        }))
    }
}

fn valid_crop([x, y]: [u32; 2]) -> bool {
    x <= 2880 && y <= 2664 && x.is_multiple_of(36) && y.is_multiple_of(36)
}

fn valid_eyes(eyes: &[[f32; 11]; 2]) -> bool {
    let span = f64::from(eyes[1][4]) - f64::from(eyes[0][4]);
    (0.04 - 1e-8..=0.09 + 1e-8).contains(&span)
        && eyes.iter().all(|eye| {
            let norm: f32 = eye[7..].iter().map(|v| v * v).sum();
            [-eye[0], eye[1], eye[2], -eye[3]]
                .iter()
                .all(|v| (0.05..=5.0).contains(v))
                && eye[4..7].iter().all(|v| v.abs() <= 0.2)
                && (0.99..=1.01).contains(&norm)
        })
}

fn check_pose(id: u64, pose: &[f32; 8]) -> Result<(), Error> {
    let norm: f32 = pose[3..7].iter().map(|x| x * x).sum();
    if (1..=i64::MAX as u64).contains(&id)
        && pose[..3].iter().all(|v| v.abs() <= 10_000.0)
        && (0.999..=1.001).contains(&norm)
        && (0.045..=0.085).contains(&pose[7])
    {
        Ok(())
    } else {
        Err(Error::InvalidPose)
    }
}

/// Classify the first VCL NAL. This is a recovery gate, not an HEVC decoder.
/// Only read the headers up to that slice, never scan the compressed picture.
fn random_access(bytes: &[u8]) -> Result<bool, Error> {
    legend::is_idr(bytes, Codec::Hevc).map_err(|_| Error::InvalidAccessUnit)
}

pub(super) struct Reader {
    aadt: Option<AadtProfile>,
    coded: [u32; 2],
    config_id: u32,
    preset: u32,
    pending: Option<(u32, AadtProfile, u32)>,
    last: u32,
    skip: Option<u32>,
    start_ms: u64,
    need_key: bool,
}

impl Reader {
    pub(super) fn new(mem: Shared<'_>, config: Config, start_ms: u64) -> Result<Self, Error> {
        let [w, h] = config.render;
        let [inner, outer] = config.density;
        if !(1..=1000).contains(&config.mbps)
            || !matches!(config.fps, 45 | 90)
            || !(1.0..=2.5).contains(&config.tan_half)
            || !matches!(config.preset, 1 | 3 | 5)
            || (config.openvr_gaze && !config.eye_tracking)
            || !(960..=7680).contains(&w)
            || !(888..=7104).contains(&h)
            || !w.is_multiple_of(8)
            || !h.is_multiple_of(8)
            || !(config.density == [1000, 1000]
                || ((750..=1000).contains(&inner) && (250..=670).contains(&outer)))
        {
            return Err(Error::InvalidConfig);
        }
        let encode = |n: u32| (n * (inner + 3 * outer) + 16_000) / 32_000 * 8;
        let aadt = config
            .legend_plus
            .then(|| AadtProfile::new(w as u16).map(|p| p.with_codec(config.aadt_codec)))
            .transpose()
            .map_err(|_| Error::InvalidConfig)?;
        let expected = if let Some(profile) = aadt {
            let square = config.coded[0] == config.coded[1];
            let layout = profile.layout(square);
            if w != h
                || (profile.codec.planar() && (square || w > 3120))
                || config.density != [layout.inner.into(), layout.outer.into()]
                || config.narrow_focus
                || !config.eye_tracking
                || !config.openvr_gaze
                || config.fps != 90
                || config.mbps < 20
            {
                return Err(Error::InvalidConfig);
            }
            profile.coded(square).map(u32::from)
        } else if config.narrow_focus {
            if config.render != [7680, 7104]
                || config.density != [1000, 250]
                || !config.eye_tracking
                || !config.openvr_gaze
            {
                return Err(Error::InvalidConfig);
            }
            [4448, 2056]
        } else {
            [2 * encode(w).min(3840), encode(h).min(3552)]
        };
        if config.coded != expected {
            return Err(Error::InvalidConfig);
        }
        for (i, v) in [
            w,
            h,
            config.coded[0],
            config.coded[1],
            inner,
            outer,
            config.preset,
            u32::from(config.eye_tracking)
                | (u32::from(config.openvr_gaze) << 1)
                | (u32::from(config.narrow_focus) << 2)
                | (u32::from(config.legend_plus) << 3)
                | ((u32::from(config.legend_plus) * config.aadt_codec as u32) << 4),
        ]
        .into_iter()
        .enumerate()
        {
            mem.word(VIDEO + 4 * i).store(v, Relaxed);
        }
        for (at, value) in [
            (AUX_CAP, AUX1),
            (56, config.mbps),
            (60, config.fps),
            (128, 1),
            (140, 2),
            (192, config.tan_half.to_bits()),
            (196, 11),
            (TRAILER + 4, u32::from_le_bytes(*b"PVS6")),
        ] {
            mem.word(at).store(value, Relaxed);
        }
        // Publish the configuration only after all fields are initialized.
        mem.word(0).store(u32::from_le_bytes(*b"PVR1"), Release);
        Ok(Self {
            coded: config.coded,
            aadt,
            config_id: 0,
            preset: config.preset,
            pending: None,
            last: 0,
            skip: None,
            start_ms,
            need_key: true,
        })
    }

    pub(super) fn request_video(
        &mut self,
        mem: Shared<'_>,
        render: u16,
        mbps: u16,
        preset: u16,
        codec: Codec,
    ) -> Result<(), Error> {
        let profile = AadtProfile::new(render)
            .map_err(|_| Error::InvalidConfig)?
            .with_codec(codec);
        let cap = mem.word(VIDEO_CAP).load(Acquire);
        if self.aadt.is_none()
            || !(20..=1000).contains(&mbps)
            || !matches!(preset, 1 | 3 | 5)
            || self.pending.is_some()
            || cap & 1 == 0
            || (codec.without_packing() == Codec::Av1 && cap & 4 == 0)
            || (codec.without_packing() == Codec::Hevc10 && cap & 8 == 0)
            || (codec.planar() && codec != Codec::Hevc444 && cap & 32 == 0)
            || (codec.without_packing() == Codec::Av1Ten && cap & 16 == 0)
            || (codec.planar() && (render > 3120 || self.coded[0] == self.coded[1]))
            || (cap & 2 == 0 && (preset != 1 || codec != Codec::Avc))
        {
            return Err(Error::InvalidConfig);
        }
        let id = mem.get(VIDEO_REQUEST).wrapping_add(1).max(1);
        self.pending = Some((id, profile, preset.into()));
        mem.word(VIDEO_RENDER).store(render.into(), Relaxed);
        mem.word(VIDEO_MBPS).store(mbps.into(), Relaxed);
        mem.word(VIDEO_PRESET).store(preset.into(), Relaxed);
        mem.word(VIDEO_CODEC).store(codec as u32, Relaxed);
        mem.word(VIDEO_REQUEST).store(id, Release);
        Ok(())
    }

    pub(super) fn video_reply(&mut self, mem: Shared<'_>) -> Option<Result<(), u32>> {
        let (id, profile, preset) = self.pending?;
        if mem.word(VIDEO_REPLY).load(Acquire) != id {
            return None;
        }
        self.pending = None;
        let error = mem.get(VIDEO_ERROR);
        if error != 0 {
            return Some(Err(error));
        }
        self.config_id = id;
        if self.aadt != Some(profile) || self.preset != preset {
            let square = self.coded[0] == self.coded[1];
            self.coded = profile.coded(square).map(u32::from);
            self.aadt = Some(profile);
            self.preset = preset;
            self.need_key = true;
        }
        Some(Ok(()))
    }

    pub(super) fn reset(&mut self, mem: Shared<'_>, now: u64) {
        mem.headset_input(0, 0);
        mem.set_overlay(false);
        mem.write_gaze(0, [0., 0., 0., 1.], 0);
        mem.write_pose(0, [0.0; 8], 0, 0);
        self.resume_video(mem, now);
    }

    pub(super) fn resume_video(&mut self, mem: Shared<'_>, now: u64) {
        mem.request_idr();
        self.start_ms = now;
        self.need_key = true;
        let seq = mem.word(FRAME_SEQ).load(Acquire);
        self.skip = (seq & 1 != 0).then(|| seq.wrapping_add(1));
        if self.skip.is_none() {
            self.last = seq;
            mem.word(ACK).store(seq, Release);
        }
    }

    pub(super) fn poll(
        &mut self,
        mem: Shared<'_>,
        now: impl FnOnce() -> u64,
    ) -> Result<Option<Frame>, Error> {
        let seq = mem.word(FRAME_SEQ).load(Acquire);
        if seq == self.last || seq & 1 != 0 {
            return Ok(None);
        }
        // Publication of the first new picture can race our reply check.
        // Leave it owned by us until video_reply has installed its geometry.
        let config = mem.get(FRAME_CONFIG);
        if self.pending.is_some_and(|(id, ..)| id == config) {
            return Ok(None);
        }
        let snapshot = if self.skip.take() == Some(seq) || config != self.config_id {
            Ok(None)
        } else {
            mem.snapshot(seq, self.start_ms, now(), self.coded, self.aadt)
        };
        let gap = seq != self.last.wrapping_add(2);
        self.last = seq;
        // Acknowledge even invalid/stale slots. Any subsequent processing uses
        // only owned data; neither compression nor socket writes block reuse.
        mem.word(ACK).store(seq, Release);
        let require_idr = self.need_key || gap;
        self.need_key = true;
        let Some(mut frame) = snapshot? else {
            mem.request_idr();
            return Ok(None);
        };
        frame.keyframe = if let Some(profile) = self.aadt {
            legend::pair_is_idr(&frame.hevc, profile.codec).map_err(|_| Error::InvalidAccessUnit)?
        } else {
            random_access(&frame.hevc)?
        };
        if require_idr && !frame.keyframe {
            mem.request_idr();
            return Ok(None);
        }
        self.need_key = false;
        Ok(Some(frame))
    }
}

#[cfg(test)]
mod tests;
