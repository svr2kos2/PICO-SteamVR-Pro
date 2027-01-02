//! The live client requests a description before creating its XR session.
//! VID4 uses one coded surface per eye and a shared AADT reference grid.
use super::{AadtProfile, Codec, Hello, bytes, ensure, floats, norm2, packet};
use std::io::{self, Read, Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoLayout {
    pub render_width: u16,
    pub render_height: u16,
    pub inner: u16,
    pub outer: u16,
    pub codec: Codec,
    /// VID4 compact canvas. PVS9 carries its dimensions, the AADT grid is unchanged.
    pub square_aadt: bool,
}

impl VideoLayout {
    pub const LEGEND_PLUS: Self = AadtProfile::LEGEND_PLUS.layout(false);
    pub const AADT_SQUARE: Self = AadtProfile::LEGEND_PLUS.layout(true);

    pub fn hello(self) -> io::Result<Hello> {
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
        Ok(Hello {
            width,
            height,
            ..Hello::default()
        })
    }
    pub fn write(self, out: &mut impl Write) -> io::Result<()> {
        let mut b = Vec::with_capacity(40);
        self.hello()?.write(&mut b)?;
        b.extend(b"VID4");
        for x in [
            self.render_width,
            self.render_height,
            self.inner,
            self.outer,
        ] {
            b.extend(x.to_be_bytes());
        }
        // Bit 0 requires EYE1. Bits 1..3 select the negotiated codec.
        let flags = 1 | (self.codec as u32) << 1;
        b.extend(flags.to_be_bytes());
        out.write_all(&b)
    }
    pub fn write_change(self, out: &mut impl Write) -> io::Result<()> {
        let mut packet = Vec::with_capacity(44);
        packet.extend_from_slice(b"CFG1");
        self.write(&mut packet)?;
        out.write_all(&packet)
    }
    pub fn read(input: &mut impl Read) -> io::Result<Self> {
        let hello = Hello::read(input)?;
        let mut b = [0; 12];
        input.read_exact(&mut b)?;
        ensure(&b[..4] == b"VID4", "expected VID4")?;
        let n = |offset| u16::from_be_bytes(bytes(&b, offset));
        let mut layout = Self {
            render_width: n(4),
            render_height: n(6),
            inner: n(8),
            outer: n(10),
            codec: Codec::Hevc,
            square_aadt: hello.height == hello.width,
        };
        let mut flags = [0; 4];
        input.read_exact(&mut flags)?;
        let flags = u32::from_be_bytes(flags);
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
        ensure(
            layout.hello()? == hello,
            "PVS9 dimensions do not match video offer",
        )?;
        Ok(layout)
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
            l.write(&mut b).unwrap();
            assert_eq!(&b[4..6], &2176u16.to_be_bytes());
            assert_eq!(&b[6..8], &height.to_be_bytes());
            assert_eq!(&b[24..28], b"VID4");
            assert_eq!(VideoLayout::read(&mut b.as_slice()).unwrap(), l);
            for i in [5, 7, 27, 29, 31, 33, 35, 36, 39] {
                let mut other = b.clone();
                other[i] ^= 1;
                assert!(VideoLayout::read(&mut other.as_slice()).is_err());
            }
            b[6..8].copy_from_slice(&2160u16.to_be_bytes());
            assert!(VideoLayout::read(&mut b.as_slice()).is_err());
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
