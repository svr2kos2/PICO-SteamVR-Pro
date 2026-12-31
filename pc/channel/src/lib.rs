//! Host side of the packed-stereo PVR1 Win64 shared-memory interface.
//!
//! One host writes poses and consumes encoded frames. A single native producer
//! owns each frame slot until publication, and cannot reuse it until ACK.
//! The returned frame owns its payloads; networking never holds the slot.

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod input;
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
mod slot;
#[cfg(all(windows, target_arch = "x86_64"))]
mod windows;
#[cfg(all(windows, target_arch = "x86_64"))]
pub use windows::Host;

/// The Lab host and its installed driver use a different mapping.
pub const MAPPING_NAME: &str = r"Local\PSVRP_Pro_Stream_1";
pub const MAX_HEVC: usize = 8 * 1024 * 1024;
pub const AUX_BYTES: usize = 1920 * 888 * 2;

#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub mbps: u32,
    pub fps: u32,
    pub tan_half: f32,
    pub render: [u32; 2],
    pub coded: [u32; 2],
    pub density: [u32; 2],
    pub preset: u32,
    pub eye_tracking: bool,
    pub openvr_gaze: bool,
    pub narrow_focus: bool,
    pub legend_plus: bool,
    /// VID4 only. Single-stream legacy profiles always use HEVC.
    pub aadt_codec: psvrp_protocol::Codec,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mbps: 100,
            fps: 90,
            tan_half: 1.15,
            render: [1920, 1776],
            coded: [3840, 1776],
            density: [1000, 1000],
            preset: 1,
            eye_tracking: false,
            openvr_gaze: false,
            narrow_focus: false,
            legend_plus: false,
            aadt_codec: psvrp_protocol::Codec::Avc,
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Error {
    InvalidConfig,
    InvalidOptics,
    OpticsAlreadySet,
    InvalidPose,
    InvalidFrame,
    InvalidAccessUnit,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidConfig => "invalid packed stereo configuration",
            Self::InvalidOptics => "invalid eye projection or transform",
            Self::OpticsAlreadySet => "projection is immutable for this mapping",
            Self::InvalidPose => "invalid PVR1 position, orientation or IPD",
            Self::InvalidFrame => "invalid PVR1 frame metadata",
            Self::InvalidAccessUnit => "invalid Annex B HEVC access unit",
        })
    }
}

impl std::error::Error for Error {}

pub struct Frame {
    /// Even sequence, increments by two and wraps through zero.
    pub seq: u32,
    pub pose_id: u64,
    /// Position (m), orientation (xyzw), IPD (m).
    pub pose: [f32; 8],
    pub tick_ms: u64,
    pub encode_us: u32,
    /// Driver-selected color source, local to this PC. 0 stereo, 1 fixed
    /// quad views, 2 gaze-driven quad views. Not part of the wire packet.
    pub quad_mode: u32,
    /// PC-only performance counter ticks, not headset times.
    pub published_qpc: u64,
    pub copy_qpc: u64,
    pub submit_qpc: u64,
    pub focus_ns: u64,
    pub left: [u32; 2],
    pub right: [u32; 2],
    pub focus_flags: u32,
    pub live_depth: bool,
    /// Parameter sets followed by an IDR in this access unit.
    pub keyframe: bool,
    pub hevc: Vec<u8>,
    /// Raw 1920 x 888 RG8, before wire compression.
    pub aux: std::borrow::Cow<'static, [u8]>,
}
