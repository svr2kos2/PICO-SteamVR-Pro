//! VID4 uses one square reference grid per eye. Canvas padding never
//! contributes to either the focus coordinates or the visible image.
use super::{VideoLayout, ensure};
use std::io;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Codec {
    #[default]
    Avc = 0,
    Hevc = 1,
    Av1 = 2,
    Hevc10 = 3,
    #[serde(rename = "av1_10")]
    Av1Ten = 4,
    /// Three full-resolution component tiles in the luma plane of HEVC Main10.
    Hevc444 = 5,
    #[serde(rename = "hevc444_8")]
    HevcPlanar8 = 6,
    #[serde(rename = "av1_444_8")]
    Av1Planar8 = 7,
    #[serde(rename = "av1_444_10")]
    Av1Planar10 = 8,
}

impl Codec {
    pub fn planar(self) -> bool {
        matches!(
            self,
            Self::Hevc444 | Self::HevcPlanar8 | Self::Av1Planar8 | Self::Av1Planar10
        )
    }

    pub fn without_packing(self) -> Self {
        match self {
            Self::Hevc444 => Self::Hevc10,
            Self::HevcPlanar8 => Self::Hevc,
            Self::Av1Planar8 => Self::Av1,
            Self::Av1Planar10 => Self::Av1Ten,
            codec => codec,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AadtProfile {
    render: u16,
    pub codec: Codec,
}

impl AadtProfile {
    pub const SIZES: [u16; 8] = [1728, 1920, 2208, 2592, 3120, 3480, 4320, 5184];
    pub const LEGEND_PLUS: Self = Self {
        render: 5184,
        codec: Codec::Avc,
    };

    pub fn new(render: u16) -> io::Result<Self> {
        ensure(Self::SIZES.contains(&render), "invalid VID4 render size")?;
        Ok(Self {
            render,
            codec: Codec::Avc,
        })
    }

    pub const fn with_codec(self, codec: Codec) -> Self {
        Self { codec, ..self }
    }

    pub const fn layout(self, square: bool) -> VideoLayout {
        VideoLayout {
            render_width: self.render,
            render_height: self.render,
            codec: self.codec,
            inner: 1000,
            outer: if self.render < 3000 { 600 } else { 400 },
            narrow_focus: false,
            legend_plus: true,
            square_aadt: square,
        }
    }

    pub fn coded(self, square: bool) -> [u16; 2] {
        let color = if self.render < 3000 {
            self.render / 2
        } else {
            5 * self.render / 12
        };
        let width = color.next_multiple_of(64);
        let height = if square {
            width
        } else {
            // Full-width colour, one third height for alpha and 256 spare rows.
            (color + color.div_ceil(3) + 256).next_multiple_of(64)
        };
        if self.codec.planar() {
            [3 * width, height]
        } else {
            [width, height]
        }
    }

    pub fn valid_focus(self, eye: [u32; 2]) -> bool {
        let r = u32::from(self.render);
        // The phase keeps the dense region on whole colour pixels.
        let (step, bias) = if r < 3000 {
            (5, (r / 2) % 5)
        } else {
            (25, if r == 5184 { 2 } else { 0 })
        };
        eye.into_iter()
            .all(|x| (7 * r / 24..=17 * r / 24).contains(&x) && x % step == bias)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_match_each_eye_canvas_and_quantized_focus() {
        for (r, w, h, center, count) in [
            (1728, 896, 1408, 869, 145),
            (1920, 960, 1536, 960, 161),
            (2208, 1152, 1728, 1109, 185),
            (2592, 1344, 1984, 1296, 217),
            (3120, 1344, 2048, 1550, 52),
            (3480, 1472, 2240, 1750, 58),
            (4320, 1856, 2688, 2150, 72),
            (5184, 2176, 3136, 2602, 86),
        ] {
            let p = AadtProfile::new(r).unwrap();
            assert_eq!(p.coded(false), [w, h]);
            assert_eq!(p.coded(true), [w, w]);
            assert!(p.valid_focus([center; 2]));
            assert!(!p.valid_focus([center, center + 1]));
            assert_eq!(
                (0..=u32::from(r))
                    .filter(|&x| p.valid_focus([x, center]))
                    .count(),
                count
            );
        }
        assert!(AadtProfile::new(3000).is_err());
    }
}
