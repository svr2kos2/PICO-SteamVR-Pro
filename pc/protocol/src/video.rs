//! The live client requests a description before creating its XR session.
//! Render dimensions are per eye. PVS9 dimensions cover a single coded eye
//! for VID4 and both eyes together for the older HEVC layouts.
use super::{AadtProfile, Codec, Hello, bytes, ensure, floats, norm2, packet};
use std::io::{self, Read, Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoLayout {
    pub render_width: u16,
    pub render_height: u16,
    pub inner: u16,
    pub outer: u16,
    /// VID3's fixed central packing, distinct from both VID1 and VID2.
    pub narrow_focus: bool,
    /// VID4, one independent access unit for each eye.
    pub legend_plus: bool,
    pub codec: Codec,
    /// VID4 compact canvas. PVS9 carries its dimensions, the AADT grid is unchanged.
    pub square_aadt: bool,
}

impl VideoLayout {
    /// Physical resolution per eye. Supersampling applies to the PC render
    /// target only. The downstream atlas stays within the same transport cap.
    pub const NATIVE_WIDTH: u16 = 3840;
    pub const NATIVE_HEIGHT: u16 = 3552;

    // The reference scale/densities describe the full-size B profile. VID3
    // replaces its mapping, not just its dimensions. See protocol/README.md.
    pub const NARROW: Self = Self {
        render_width: 7680,
        render_height: 7104,
        inner: 1000,
        outer: 250,
        narrow_focus: true,
        legend_plus: false,
        codec: Codec::Hevc,
        square_aadt: false,
    };

    pub const LEGEND_PLUS: Self = AadtProfile::LEGEND_PLUS.layout(false);
    pub const AADT_SQUARE: Self = AadtProfile::LEGEND_PLUS.layout(true);

    pub fn foveated(self) -> bool {
        self.inner != self.outer
    }

    pub fn hello(self) -> io::Result<Hello> {
        if self.legend_plus || self.square_aadt {
            let profile = AadtProfile::new(self.render_width)?.with_codec(self.codec);
            ensure(
                self == profile.layout(self.square_aadt),
                "invalid VID4 profile",
            )?;
            ensure(
                !self.codec.planar() || (!self.square_aadt && self.render_width <= 3120),
                "invalid planar VID4 canvas",
            )?;
            let [width, height] = profile.coded(self.square_aadt);
            return Ok(Hello {
                width,
                height,
                ..Hello::default()
            });
        }
        ensure(self.codec == Codec::Hevc, "legacy layouts require HEVC")?;
        if self.narrow_focus {
            ensure(self == Self::NARROW, "invalid VID3 profile")?;
            return Ok(Hello {
                width: 4448,
                height: 2056,
                ..Hello::default()
            });
        }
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
    /// Only between complete FRM9 packets on an XRD0/1 or XRH0/1 connection.
    /// No new AUD1 offer or projection exchange accompanies a layout change.
    pub fn write_change(self, out: &mut impl Write) -> io::Result<()> {
        ensure(self.legend_plus, "CFG1 requires VID4")?;
        let mut packet = Vec::with_capacity(44);
        packet.extend_from_slice(b"CFG1");
        self.write(&mut packet)?;
        out.write_all(&packet)
    }
    /// VID1 implies EYE1 iff the video is packed. VID2 carries the input
    /// flag separately. Preserve the exact VID1 wire image where possible.
    pub fn write_offer(self, out: &mut impl Write, eye_tracking: bool) -> io::Result<()> {
        ensure(
            !(self.narrow_focus || self.legend_plus) || eye_tracking,
            "fixed atlas requires EYE1",
        )?;
        let separate = eye_tracking != self.foveated();
        let mut b = Vec::with_capacity(40);
        self.hello()?.write(&mut b)?;
        b.extend(if self.legend_plus {
            b"VID4"
        } else if self.narrow_focus {
            b"VID3"
        } else if separate {
            b"VID2"
        } else {
            b"VID1"
        });
        for x in [
            self.render_width,
            self.render_height,
            self.inner,
            self.outer,
        ] {
            b.extend(x.to_be_bytes());
        }
        if self.legend_plus {
            // Bit 0 requires EYE1. Bits 1..3 select the negotiated codec.
            let flags = 1 | (self.codec as u32) << 1;
            b.extend(flags.to_be_bytes());
        } else if self.narrow_focus {
            b.extend(3u32.to_be_bytes()); // EYE1 + narrow focus
        } else if separate {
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
        let (separate, narrow_focus) = match &b[..4] {
            b"VID1" => (false, false),
            b"VID2" => (true, false),
            b"VID3" => (true, true),
            b"VID4" => (true, false),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid video offer",
                ));
            }
        };
        let n = |offset| u16::from_be_bytes(bytes(&b, offset));
        let mut layout = Self {
            render_width: n(4),
            render_height: n(6),
            inner: n(8),
            outer: n(10),
            narrow_focus,
            legend_plus: &b[..4] == b"VID4",
            codec: Codec::Hevc,
            square_aadt: &b[..4] == b"VID4" && hello.height == hello.width,
        };
        let eyes = if separate {
            let mut flags = [0; 4];
            input.read_exact(&mut flags)?;
            let flags = u32::from_be_bytes(flags);
            if layout.legend_plus {
                layout.codec = match flags {
                    1 => Codec::Avc,
                    3 => Codec::Hevc,
                    5 => Codec::Av1,
                    7 => Codec::Hevc10,
                    9 => Codec::Av1Ten,
                    11 => Codec::Hevc444,
                    13 => Codec::HevcPlanar8,
                    15 => Codec::Av1Planar8,
                    17 => Codec::Av1Planar10,
                    _ => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "invalid VID4 flags",
                        ));
                    }
                };
            } else if narrow_focus {
                ensure(flags == 3, "invalid VID3 flags")?;
            } else {
                ensure(flags <= 1, "invalid VID2 input flags")?;
            }
            flags & 1 != 0
        } else {
            layout.foveated()
        };
        ensure(
            layout.hello()? == hello,
            "PVS9 dimensions do not match video offer",
        )?;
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
                codec: Codec::Hevc,
                render_width: w,
                render_height: h,
                inner: i,
                outer: o,
                narrow_focus: false,
                legend_plus: false,
                square_aadt: false,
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
                    codec: Codec::Hevc,
                    render_width,
                    render_height,
                    inner,
                    outer,
                    narrow_focus: false,
                    legend_plus: false,
                    square_aadt: false,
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
                    codec: Codec::Hevc,
                    render_width: 1920,
                    render_height: 1776,
                    inner: 1000,
                    outer,
                    narrow_focus: false,
                    legend_plus: false,
                    square_aadt: false,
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
    fn narrow_is_explicit_and_cannot_be_mistaken_for_either_legacy_layout() {
        let c = VideoLayout::NARROW;
        let mut b = vec![];
        c.write_offer(&mut b, true).unwrap();
        assert_eq!(&b[24..], b"VID3\x1e\x00\x1b\xc0\x03\xe8\x00\xfa\0\0\0\x03");
        let hello = c.hello().unwrap();
        assert_eq!((hello.width, hello.height), (4448, 2056));
        assert_eq!(
            VideoLayout::read_offer(&mut b.as_slice()).unwrap(),
            (c, true)
        );
        assert!(c.write_offer(&mut Vec::new(), false).is_err());
        assert!(VideoLayout::read_offer(&mut &b[..39]).is_err());
        for i in [5, 27, 29, 31, 33, 35, 36, 39] {
            let mut broken = b.clone();
            broken[i] ^= 1;
            assert!(VideoLayout::read_offer(&mut broken.as_slice()).is_err());
        }
        let legacy = VideoLayout {
            narrow_focus: false,
            legend_plus: false,
            ..c
        };
        assert_eq!(legacy.hello().unwrap().width, 6720);
    }
    #[test]
    fn vid4_accepts_only_matching_tier_geometry_and_density() {
        for render in AadtProfile::SIZES {
            for square in [false, true] {
                let layout = AadtProfile::new(render).unwrap().layout(square);
                let mut offer = Vec::new();
                layout.write(&mut offer).unwrap();
                assert_eq!(VideoLayout::read(&mut offer.as_slice()).unwrap(), layout);
                for (offset, bad) in [
                    (4, 1920),
                    (6, 2160),
                    (30, render - 8),
                    (34, 1000 - layout.outer),
                ] {
                    let mut broken = offer.clone();
                    broken[offset..offset + 2].copy_from_slice(&bad.to_be_bytes());
                    assert!(VideoLayout::read(&mut broken.as_slice()).is_err());
                }
            }
        }
    }

    #[test]
    fn vid4_codec_changes_only_the_offer_flag_and_keeps_both_canvases() {
        for square in [false, true] {
            let avc = AadtProfile::LEGEND_PLUS.layout(square);
            let hevc = AadtProfile::LEGEND_PLUS
                .with_codec(Codec::Hevc)
                .layout(square);
            let mut offer = Vec::new();
            avc.write(&mut offer).unwrap();
            let mut change = Vec::new();
            hevc.write_change(&mut change).unwrap();
            assert_eq!(&change[..4], b"CFG1");
            assert_eq!(&change[4..43], &offer[..39]);
            assert_eq!((offer[39], change[43]), (1, 3));
            assert_eq!(VideoLayout::read(&mut &change[4..]).unwrap(), hevc);
            let av1 = VideoLayout {
                codec: Codec::Av1,
                ..hevc
            };
            change.clear();
            av1.write_change(&mut change).unwrap();
            assert_eq!(change[43], 5);
            assert_eq!(VideoLayout::read(&mut &change[4..]).unwrap(), av1);
            for (codec, flag) in [(Codec::Hevc10, 7), (Codec::Av1Ten, 9)] {
                let layout = VideoLayout { codec, ..hevc };
                change.clear();
                layout.write_change(&mut change).unwrap();
                assert_eq!(change[43], flag);
                assert_eq!(VideoLayout::read(&mut &change[4..]).unwrap(), layout);
            }
            for invalid in [0, 2, 4, 6, 8, 10, 11, 13, 15, 17, 19, 255] {
                offer[39] = invalid;
                assert!(VideoLayout::read(&mut offer.as_slice()).is_err());
            }
        }
    }

    #[test]
    fn packed_formats_require_three_equal_width_tiles_and_the_tall_layout() {
        for (codec, flag) in [
            (Codec::Hevc444, 11),
            (Codec::HevcPlanar8, 13),
            (Codec::Av1Planar8, 15),
            (Codec::Av1Planar10, 17),
        ] {
            for r in AadtProfile::SIZES {
                let profile = AadtProfile::new(r).unwrap().with_codec(codec);
                assert!(profile.layout(true).hello().is_err());
                let layout = profile.layout(false);
                let mut data = Vec::new();
                if r > 3120 {
                    assert!(layout.write(&mut data).is_err());
                    continue;
                }
                layout.write(&mut data).unwrap();
                assert_eq!(data[39], flag);
                assert_eq!(VideoLayout::read(&mut data.as_slice()).unwrap(), layout);
                data[39] = 7;
                assert!(VideoLayout::read(&mut data.as_slice()).is_err());
            }
        }
    }

    #[test]
    fn legend_plus_is_fixed_and_explicit() {
        for (l, height) in [
            (VideoLayout::LEGEND_PLUS, 3136u16),
            (VideoLayout::AADT_SQUARE, 2176),
        ] {
            let mut b = vec![];
            assert!(l.write_offer(&mut b, false).is_err());
            l.write(&mut b).unwrap();
            assert_eq!(&b[4..6], &2176u16.to_be_bytes());
            assert_eq!(&b[6..8], &height.to_be_bytes());
            assert_eq!(&b[24..28], b"VID4");
            assert_eq!(VideoLayout::read(&mut b.as_slice()).unwrap(), l);
            for i in [5, 7, 27, 29, 31, 33, 35, 36, 39] {
                let mut other = b.clone();
                other[i] ^= 1;
                assert!(VideoLayout::read_offer(&mut other.as_slice()).is_err());
            }
            b[6..8].copy_from_slice(&2160u16.to_be_bytes());
            assert!(VideoLayout::read_offer(&mut b.as_slice()).is_err());
        }
        assert!(
            VideoLayout {
                square_aadt: true,
                ..VideoLayout::NARROW
            }
            .hello()
            .is_err()
        );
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
