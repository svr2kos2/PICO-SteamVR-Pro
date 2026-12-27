//! The live client requests a description before creating its XR session.
//! Render dimensions are per eye. PVS9 dimensions cover both eyes together.
use super::{Hello, bytes, ensure, floats, norm2, packet};
use std::io::{self, Read, Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoLayout {
    pub render_width: u16,
    pub render_height: u16,
    pub inner: u16,
    pub outer: u16,
}

impl VideoLayout {
    /// Physical resolution per eye. Supersampling applies to the PC render
    /// target only. The downstream atlas stays within the same transport cap.
    pub const NATIVE_WIDTH: u16 = 3840;
    pub const NATIVE_HEIGHT: u16 = 3552;

    pub fn foveated(self) -> bool {
        self.inner != self.outer
    }

    pub fn hello(self) -> io::Result<Hello> {
        ensure(
            (960..=2 * Self::NATIVE_WIDTH).contains(&self.render_width)
                && self.render_width.is_multiple_of(8)
                && (888..=2 * Self::NATIVE_HEIGHT).contains(&self.render_height)
                && self.render_height.is_multiple_of(8)
                && ((self.inner == 1000 && self.outer == 1000)
                    || ((750..=1000).contains(&self.inner) && (250..=670).contains(&self.outer))),
            "invalid VID1 profile",
        )?;
        // Integral of the symmetric ramp on either axis. Rounding is per eye.
        let density = u32::from(self.inner) + 3 * u32::from(self.outer);
        let coded = |n: u16| ((u32::from(n) * density + 16_000) / 32_000 * 8) as u16;
        Ok(Hello {
            width: 2 * coded(self.render_width).min(Self::NATIVE_WIDTH),
            height: coded(self.render_height).min(Self::NATIVE_HEIGHT),
            ..Hello::default()
        })
    }

    pub fn write(self, out: &mut impl Write) -> io::Result<()> {
        self.write_offer(out, self.foveated())
    }
    /// VID1 implies EYE1 iff the video is packed. VID2 carries the input
    /// flag separately. Preserve the exact VID1 wire image where possible.
    pub fn write_offer(self, out: &mut impl Write, eye_tracking: bool) -> io::Result<()> {
        let separate = eye_tracking != self.foveated();
        let mut b = Vec::with_capacity(40);
        self.hello()?.write(&mut b)?;
        b.extend(if separate { b"VID2" } else { b"VID1" });
        for x in [
            self.render_width,
            self.render_height,
            self.inner,
            self.outer,
        ] {
            b.extend(x.to_be_bytes());
        }
        if separate {
            b.extend(u32::from(eye_tracking).to_be_bytes());
        }
        out.write_all(&b)
    }
    pub fn read(input: &mut impl Read) -> io::Result<Self> {
        let (layout, eyes) = Self::read_offer(input)?;
        ensure(
            eyes == layout.foveated(),
            "separate eye tracking needs read_offer",
        )?;
        Ok(layout)
    }
    pub fn read_offer(input: &mut impl Read) -> io::Result<(Self, bool)> {
        let hello = Hello::read(input)?;
        let mut b = [0; 12];
        input.read_exact(&mut b)?;
        let separate = match &b[..4] {
            b"VID1" => false,
            b"VID2" => true,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid video offer",
                ));
            }
        };
        let n = |offset| u16::from_be_bytes(bytes(&b, offset));
        let layout = Self {
            render_width: n(4),
            render_height: n(6),
            inner: n(8),
            outer: n(10),
        };
        ensure(
            layout.hello()? == hello,
            "PVS9 dimensions do not match video offer",
        )?;
        let eyes = if separate {
            let mut flags = [0; 4];
            input.read_exact(&mut flags)?;
            let flags = u32::from_be_bytes(flags);
            ensure(flags <= 1, "invalid VID2 input flags")?;
            flags == 1
        } else {
            layout.foveated()
        };
        Ok((layout, eyes))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gaze {
    pub sample_ns: u64,
    pub rotation: [f32; 4],
}
impl Gaze {
    pub const MISSING: Self = Self {
        sample_ns: 0,
        rotation: [0., 0., 0., 1.],
    };
    fn validate(self) -> io::Result<()> {
        ensure(
            self.sample_ns <= i64::MAX as u64 && (0.999..=1.001).contains(&norm2(&self.rotation)),
            "invalid EYE1",
        )
    }
    pub fn read(input: &mut impl Read) -> io::Result<Self> {
        let b = packet::<28>(input, b"EYE1")?;
        let sample = Self {
            sample_ns: u64::from_be_bytes(bytes(&b, 4)),
            rotation: floats(&b, 12),
        };
        sample.validate()?;
        Ok(if sample.sample_ns == 0 {
            Self::MISSING
        } else {
            sample
        })
    }
    pub fn write(self, out: &mut impl Write) -> io::Result<()> {
        self.validate()?;
        let mut b = [0u8; 28];
        b[..4].copy_from_slice(b"EYE1");
        b[4..12].copy_from_slice(&self.sample_ns.to_be_bytes());
        for (dst, v) in b[12..].as_chunks_mut::<4>().0.iter_mut().zip(self.rotation) {
            dst.copy_from_slice(&v.to_be_bytes());
        }
        out.write_all(&b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn negotiated_stereo_sizes() {
        for (w, h, i, o, width, height) in [
            (960, 888, 750, 250, 720, 336),
            (1920, 1776, 1000, 1000, 3840, 1776),
            (3840, 3552, 1000, 333, 3840, 1776),
            (3840, 3552, 1000, 1000, 7680, 3552),
            (4800, 4440, 870, 410, 5040, 2328),
            (7680, 7104, 1000, 1000, 7680, 3552),
            (7680, 7104, 1000, 670, 7680, 3552),
            (7680, 7104, 750, 250, 5760, 2664),
        ] {
            let config = VideoLayout {
                render_width: w,
                render_height: h,
                inner: i,
                outer: o,
            };
            let mut b = vec![];
            config.write(&mut b).unwrap();
            let hello = config.hello().unwrap();
            assert_eq!((hello.width, hello.height), (width, height));
            assert_eq!(&b[24..28], b"VID1");
            assert_eq!(VideoLayout::read(&mut b.as_slice()).unwrap(), config);
            b[5] ^= 16;
            assert!(VideoLayout::read(&mut b.as_slice()).is_err());
        }
    }
    #[test]
    fn reject_out_of_bounds_profiles_before_size_limit() {
        for (render_width, render_height, inner, outer) in [
            (7688, 7104, 1000, 1000),
            (7680, 7112, 1000, 1000),
            (3840, 3552, 749, 250),
            (3840, 3552, 1001, 670),
            (3840, 3552, 750, 249),
            (3840, 3552, 1000, 671),
            (3840, 3552, 900, 1000),
        ] {
            assert!(
                VideoLayout {
                    render_width,
                    render_height,
                    inner,
                    outer
                }
                .hello()
                .is_err()
            );
        }
    }
    #[test]
    fn input_flags_are_independent_of_layout() {
        for outer in [333, 1000] {
            for eyes in [false, true] {
                let layout = VideoLayout {
                    render_width: 1920,
                    render_height: 1776,
                    inner: 1000,
                    outer,
                };
                let mut bytes = Vec::new();
                layout.write_offer(&mut bytes, eyes).unwrap();
                let separate = eyes != layout.foveated();
                assert_eq!(bytes.len(), if separate { 40 } else { 36 });
                let mut source = bytes.as_slice();
                assert_eq!(
                    VideoLayout::read_offer(&mut source).unwrap(),
                    (layout, eyes)
                );
                assert!(source.is_empty());
                if separate {
                    assert_eq!(&bytes[24..28], b"VID2");
                    assert!(VideoLayout::read_offer(&mut &bytes[..39]).is_err());
                    bytes[39] = 2;
                    assert!(VideoLayout::read_offer(&mut bytes.as_slice()).is_err());
                }
            }
        }
    }
    #[test]
    fn gaze_requires_a_unit_orientation() {
        let mut b = vec![];
        let v = Gaze {
            sample_ns: 7,
            rotation: [0., 0.6, 0., 0.8],
        };
        v.write(&mut b).unwrap();
        assert_eq!(Gaze::read(&mut b.as_slice()).unwrap(), v);
        assert!(Gaze::read(&mut &b[..27]).is_err());
        b[12..16].copy_from_slice(&f32::NAN.to_be_bytes());
        assert!(Gaze::read(&mut b.as_slice()).is_err());
    }
}
