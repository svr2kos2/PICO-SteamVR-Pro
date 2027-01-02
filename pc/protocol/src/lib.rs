//! The packed PVS9 profile used by the core. Integers and IEEE-754 floats
//! on the wire are big endian. Never use a native PVR1 struct as a packet.
mod aadt;
pub mod audio;
mod frame;
mod hands;
pub mod legend;
mod video;
pub use aadt::{AadtProfile, Codec};
pub use frame::{AUX_BYTES, Frame, MAX_AUX, MAX_HEVC};
pub use hands::{Hand, Hands};
pub use video::{Gaze, VideoLayout};

use std::io::{self, Read, Write};

fn ensure(ok: bool, what: &'static str) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::InvalidData, what))
    }
}

fn packet<const N: usize>(input: &mut impl Read, magic: &[u8; 4]) -> io::Result<[u8; N]> {
    let mut data = [0; N];
    input.read_exact(&mut data)?;
    ensure(&data[..4] == magic, "unexpected packet type")?;
    Ok(data)
}

// The caller supplies a fixed-size header, already read in full.
fn bytes<const N: usize>(data: &[u8], offset: usize) -> [u8; N] {
    data[offset..offset + N].try_into().unwrap()
}
fn floats<const N: usize>(data: &[u8], offset: usize) -> [f32; N] {
    std::array::from_fn(|i| f32::from_be_bytes(bytes(data, offset + 4 * i)))
}
fn norm2(q: &[f32]) -> f64 {
    q.iter().map(|&x| f64::from(x).powi(2)).sum()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hello {
    pub width: u16,
    pub height: u16,
    pub fps: u16,
    pub buffer: u16,
    pub ipd: f32,
}

impl Default for Hello {
    fn default() -> Self {
        Self {
            width: 3840,
            height: 1776,
            fps: 90,
            buffer: 2,
            ipd: 0.064,
        }
    }
}

impl Hello {
    fn validate(&self) -> io::Result<()> {
        ensure(
            (720..=7680).contains(&self.width)
                && self.width.is_multiple_of(16)
                && (336..=3552).contains(&self.height)
                && self.height.is_multiple_of(8)
                && matches!(self.fps, 45 | 90)
                && self.buffer <= 2
                && (0.04..=0.09).contains(&self.ipd),
            "invalid PVS9 settings",
        )
    }

    pub fn write(&self, out: &mut impl Write) -> io::Result<()> {
        self.validate()?;
        let mut b = [0; 24];
        b[..4].copy_from_slice(b"PVS9");
        for (slot, v) in b[4..12].as_chunks_mut::<2>().0.iter_mut().zip([
            self.width,
            self.height,
            self.fps,
            self.buffer,
        ]) {
            slot.copy_from_slice(&v.to_be_bytes());
        }
        // +0.0 requests VIEW optics. Zero depth grid, packed auxiliary plane.
        b[16..20].copy_from_slice(&self.ipd.to_be_bytes());
        out.write_all(&b)
    }

    pub fn read(input: &mut impl Read) -> io::Result<Self> {
        let b = packet::<24>(input, b"PVS9")?;
        ensure(
            b[12..16] == [0; 4] && b[20..] == [0; 4],
            "expected packed stereo with negotiated optics",
        )?;
        let hello = Self {
            width: u16::from_be_bytes(bytes(&b, 4)),
            height: u16::from_be_bytes(bytes(&b, 6)),
            fps: u16::from_be_bytes(bytes(&b, 8)),
            buffer: u16::from_be_bytes(bytes(&b, 10)),
            ipd: f32::from_be_bytes(bytes(&b, 16)),
        };
        hello.validate()?;
        Ok(hello)
    }
}

/// Per eye: signed L/R/U/D tangents, translation in metres, xyzw quaternion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Optics(pub [[f32; 11]; 2]);
impl Optics {
    fn validate(&self) -> io::Result<()> {
        for eye in self.0 {
            let [l, r, u, d, ..] = eye;
            ensure(
                [-l, r, u, -d].iter().all(|v| (0.05..=5.0).contains(v))
                    && eye[4..7].iter().all(|v| v.abs() <= 0.2)
                    && (0.99..=1.01).contains(&norm2(&eye[7..])),
                "invalid XRF2 eye",
            )?;
        }
        let separation = f64::from(self.0[1][4]) - f64::from(self.0[0][4]);
        ensure(
            (0.04 - 1e-8..=0.09 + 1e-8).contains(&separation),
            "invalid eye separation",
        )
    }
    pub fn read(input: &mut impl Read) -> io::Result<Self> {
        let b = packet::<92>(input, b"XRF2")?;
        Self::decode(&b)
    }
    /// VID4 requests carry peripheral VRS support and hand tracker readiness.
    pub fn read_vid4_request(input: &mut impl Read) -> io::Result<(Self, bool, bool)> {
        let mut b = [0; 92];
        input.read_exact(&mut b)?;
        let vrs = match &b[..4] {
            b"XRD0" | b"XRH0" => false,
            b"XRD1" | b"XRH1" => true,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unexpected VID4 optics request",
                ));
            }
        };
        Ok((Self::decode(&b)?, vrs, b[2] == b'H'))
    }
    fn decode(b: &[u8; 92]) -> io::Result<Self> {
        let result = Self([floats(b, 4), floats(b, 48)]);
        result.validate()?;
        Ok(result)
    }
    pub fn write(&self, out: &mut impl Write) -> io::Result<()> {
        self.validate()?;
        let mut b = [0; 92];
        b[..4].copy_from_slice(b"XRF2");
        for (slot, v) in b[4..]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(self.0.iter().flatten())
        {
            slot.copy_from_slice(&v.to_be_bytes());
        }
        out.write_all(&b)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub id: u64,
    /// Headset monotonic clock. Do not subtract this from PC time.
    pub sample_ns: u64,
    pub values: [f32; 8],
}

impl Pose {
    pub fn validate(&self) -> io::Result<()> {
        let v = &self.values;
        ensure(
            (1..=i64::MAX as u64).contains(&self.id)
                && (1..=i64::MAX as u64).contains(&self.sample_ns)
                && v[..3].iter().all(|x| x.abs() <= 10_000.)
                && (0.999..=1.001).contains(&norm2(&v[3..7]))
                && (0.045..=0.085).contains(&v[7]),
            "invalid head pose",
        )
    }
    pub fn read(input: &mut impl Read) -> io::Result<Self> {
        let b = packet::<52>(input, b"POS1")?;
        let pose = Self {
            id: u64::from_be_bytes(bytes(&b, 4)),
            sample_ns: u64::from_be_bytes(bytes(&b, 12)),
            values: floats(&b, 20),
        };
        pose.validate()?;
        Ok(pose)
    }
    pub fn write(&self, out: &mut impl Write) -> io::Result<()> {
        self.validate()?;
        let mut b = [0; 52];
        b[..4].copy_from_slice(b"POS1");
        b[4..12].copy_from_slice(&self.id.to_be_bytes());
        b[12..20].copy_from_slice(&self.sample_ns.to_be_bytes());
        for (slot, v) in b[20..].as_chunks_mut::<4>().0.iter_mut().zip(self.values) {
            slot.copy_from_slice(&v.to_be_bytes());
        }
        out.write_all(&b)
    }
}

/// PSV1 is always preceded by NEW1 or RSM1. Feature bits express what this
/// connection can use, including per-launch consent, not release history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Features(u32);

impl Features {
    pub const HEVC: u32 = 1;
    pub const AV1: u32 = 2;
    pub const TEN_BIT: u32 = 4;
    pub const PLANAR: u32 = 8;
    pub const HANDS: u32 = 16;
    pub const CONTROLS: u32 = 32;
    pub const ANCHORS: u32 = 64;
    pub const HEADSET: u32 = 128;
    pub const FACE: u32 = 256;
    pub const FLOOR: u32 = 512;
    pub const TELEMETRY: u32 = 1024;

    pub fn new(bits: u32) -> io::Result<Self> {
        ensure(
            bits & !0x7ff == 0
                && (bits & (Self::TEN_BIT | Self::PLANAR) == 0
                    || bits & (Self::HEVC | Self::AV1) != 0),
            "invalid PSV1 features",
        )?;
        Ok(Self(bits))
    }
    pub fn has(self, feature: u32) -> bool {
        self.0 & feature != 0
    }
    pub fn read(input: &mut impl Read) -> io::Result<Self> {
        let bytes = packet::<8>(input, b"PSV1")?;
        Self::new(u32::from_be_bytes(bytes[4..].try_into().unwrap()))
    }
    pub fn write(self, output: &mut impl std::io::Write) -> io::Result<()> {
        output.write_all(b"PSV1")?;
        output.write_all(&self.0.to_be_bytes())
    }
}
