//! XrFaceExpressionBD directly to the VRChat v1 tracking key order.
//! https://creators.vrchat.com/avatars/face-tracking/osc/
//! PICO Space Pro 1.0.1 calibration, without a VRCFT parameter layer.

use super::{DATA, Frame, GAZE, LOWER, Settings, TIMEOUT, UPPER};
use std::time::Duration;

struct Keys([f32; 102]);

#[derive(Default)]
pub(super) struct Mapper {
    wink: bool,
    lids: [f32; 2],
    previous: Option<(u32, Keys)>,
}

impl Mapper {
    pub(super) fn map(&mut self, frame: &Frame, settings: &Settings, dt: Duration) -> [u8; 102] {
        let mask = frame.flags & DATA;
        if dt >= TIMEOUT {
            *self = Self::default();
        }
        let mut keys = Keys([0.; 102]);
        if mask & GAZE != 0 {
            keys.gaze(frame.pitch, frame.yaw);
        }
        let w = &frame.weights;
        if mask & UPPER != 0 {
            keys.upper(w, self.blink([w[12], w[5]], settings.wink_latch));
        } else {
            self.wink = false;
        }
        if mask & LOWER != 0 {
            keys.lower(w, settings);
        }

        // Smooth only brows and lower face, and never across a tracking gap.
        if settings.smoothing_ms != 0 && mask != 0 {
            if let Some((last_mask, old)) = &self.previous
                && *last_mask == mask
            {
                let retain = (-dt.as_secs_f32() * 1000. / settings.smoothing_ms as f32).exp();
                for (now, prev) in keys.0[18..].iter_mut().zip(&old.0[18..]) {
                    *now += retain * (prev - *now);
                }
            }
            self.previous = Some((mask, Keys(keys.0)));
        } else {
            self.previous = None;
        }
        keys.0.map(|v| (v.clamp(0., 1.) * 255.) as u8)
    }

    // Keep a clearly detected wink through a brief symmetric half-blink.
    // A real blink or two open eyes release it immediately.
    fn blink(&mut self, lids: [f32; 2], enabled: bool) -> [f32; 2] {
        let low = lids[0].min(lids[1]);
        let high = lids[0].max(lids[1]);
        if !enabled || high <= 0.30 || low >= 0.65 {
            self.wink = false;
        } else if low <= 0.30 && high >= 0.65 {
            self.wink = true;
        }
        if !(self.wink && low >= 0.35 && high < 0.65 && high - low < 0.10) {
            self.lids = lids;
        }
        self.lids
    }
}

impl Keys {
    fn gaze(&mut self, pitch: f32, yaw: f32) {
        // Independent of the CenterPitchYaw output switch. Both paths use the
        // same calibrated angles; positive pitch looks down, positive yaw right.
        let x = yaw / 35.;
        let y = pitch / 30.;
        self.0[..8].copy_from_slice(&[x, -x, -y, y, -x, x, -y, y]);
    }

    fn upper(&mut self, w: &[f32; 52], lids: [f32; 2]) {
        // All VRChat bilateral pairs are right first. Leave pupils neutral.
        let k = &mut self.0;
        k[8..10].copy_from_slice(&lids);
        k[14..16].copy_from_slice(&[w[17], w[10]]); // Squint
        k[16..18].copy_from_slice(&[w[18] * 1.25, w[11] * 1.25]); // Wide
        let down = [(w[1] * 1.25).min(1.), (w[0] * 1.25).min(1.)];
        k[18..20].copy_from_slice(&down); // Brow pinch
        k[20..22].copy_from_slice(&down); // Brow lowerer
        k[22..24].fill(w[2]); // Inner up
        k[24..26].copy_from_slice(&[(w[4] * 1.15).min(1.), (w[3] * 1.15).min(1.)]);
    }

    fn lower(&mut self, w: &[f32; 52], settings: &Settings) {
        let k = &mut self.0;
        k[30..32].copy_from_slice(&[w[23], w[22]]); // Cheek squint

        // PICO reports one puff strength. Above the threshold a sideways
        // mouth suppresses the cheek on that same side.
        let puff = w[21];
        let left = w[27] - w[28];
        k[32] = if puff > 0.25 && left < -0.15 {
            0.
        } else {
            puff
        };
        k[33] = if puff > 0.25 && left > 0.15 { 0. } else { puff };
        k[36] = gain(w[50], settings.jaw_gain);
        k[37..40].copy_from_slice(&[w[49], w[48], w[47]]); // Right, left, forward
        k[43] = w[24]; // Mouth closed
        k[44..46].fill(w[38]); // Upper roll
        k[46..48].fill(w[37]); // Lower roll
        k[50..54].fill(w[25]); // Funnel
        k[54..58].fill(w[26]); // Pucker
        k[58..60].copy_from_slice(&[w[46], w[45]]); // Upper up
        k[62..64].copy_from_slice(&[w[20], w[19]]); // Nose sneer
        k[64..66].copy_from_slice(&[w[44], w[43]]); // Lower down
        let sides = [(-left).max(0.), left.max(0.)];
        k[66..68].copy_from_slice(&sides); // Upper sideways
        k[68..70].copy_from_slice(&sides); // Lower sideways
        let smile = [
            gain(w[30], settings.smile_gain),
            gain(w[29], settings.smile_gain),
        ];
        k[70..72].copy_from_slice(&smile); // Corner pull
        k[72..74].copy_from_slice(&smile); // Corner slant
        k[74..76].copy_from_slice(&[w[32], w[31]]); // Frown
        k[76..78].copy_from_slice(&[w[36], w[35]]); // Stretch
        k[78..80].copy_from_slice(&[w[34], w[33]]); // Dimple
        k[80..82].copy_from_slice(&[w[40], w[39]]); // Raiser
        k[82..84].copy_from_slice(&[w[42], w[41]]); // Press
        k[86] = w[51]; // Tongue out
    }
}

fn gain(value: f32, percent: u16) -> f32 {
    (value * (percent as f32 / 100.)).min(1.)
}

#[cfg(test)]
mod tests {
    use super::*;
    const DT: Duration = Duration::from_millis(10);

    fn face_frame() -> Frame {
        Frame {
            flags: 3,
            ..Frame::default()
        }
    }

    #[test]
    fn per_channel_reference_in_bd_order() {
        // All 52 inputs at half-scale expose old gain/threshold regressions.
        // BD's eight look channels are intentionally replaced by local angles.
        let expected: [&[usize]; 52] = [
            &[19, 21],
            &[18, 20],
            &[22, 23],
            &[25],
            &[24],
            &[9],
            &[],
            &[],
            &[],
            &[],
            &[15],
            &[17],
            &[8],
            &[],
            &[],
            &[],
            &[],
            &[14],
            &[16],
            &[63],
            &[62],
            &[32, 33],
            &[31],
            &[30],
            &[43],
            &[50, 51, 52, 53],
            &[54, 55, 56, 57],
            &[67, 69],
            &[66, 68],
            &[71, 73],
            &[70, 72],
            &[75],
            &[74],
            &[79],
            &[78],
            &[77],
            &[76],
            &[46, 47],
            &[44, 45],
            &[81],
            &[80],
            &[83],
            &[82],
            &[65],
            &[64],
            &[59],
            &[58],
            &[39],
            &[38],
            &[37],
            &[36],
            &[86],
        ];
        for (slot, indices) in expected.iter().enumerate() {
            let mut frame = face_frame();
            frame.weights[slot] = 0.5;
            let mut target = [0; 102];
            for &idx in *indices {
                target[idx] = match slot {
                    0 | 1 | 11 | 18 => 159,
                    3 | 4 => 146,
                    _ => 127,
                };
            }
            assert_eq!(
                Mapper::default().map(&frame, &Settings::default(), DT),
                target,
                "BD {slot}"
            );
        }
    }

    #[test]
    fn independent_smile_roll_pucker_and_funnel() {
        let mut f = face_frame();
        f.weights[29] = 0.5;
        f.weights[37] = 1.;
        f.weights[26] = 1.;
        f.weights[25] = 0.1;
        f.weights[50] = 0.8;
        let conf = Settings {
            jaw_gain: 150,
            smile_gain: 80,
            ..Settings::default()
        };
        let k = Mapper::default().map(&f, &conf, DT);
        assert_eq!((k[36], k[71], k[73], k[46]), (255, 102, 102, 255));
        assert_eq!(k[50..54], [25; 4]);
        assert_eq!(k[54..58], [255; 4]);
    }

    #[test]
    fn puff_uses_raw_strength_and_mouth_difference() {
        let mut f = face_frame();
        f.weights[21] = 0.6;
        f.weights[27] = 0.5;
        f.weights[28] = 0.25;
        let mut mapper = Mapper::default();
        let conf = Settings::default();
        let k = mapper.map(&f, &conf, DT);
        assert_eq!(k[32..34], [153, 0]);
        assert_eq!(k[66..70], [0, 63, 0, 63]);
        f.weights.swap(27, 28);
        assert_eq!(mapper.map(&f, &conf, DT)[32..34], [0, 153]);
        f.weights[21] = 0.25;
        assert_eq!(mapper.map(&f, &conf, DT)[32..34], [63, 63]);
    }

    #[test]
    fn gaze_has_its_own_validity_and_no_second_gain() {
        let mut f = Frame {
            flags: 4,
            pitch: -15.,
            yaw: 35.,
            ..Frame::default()
        };
        let mut mapper = Mapper::default();
        let mut conf = Settings::default();
        assert_eq!(
            mapper.map(&f, &conf, DT)[..8],
            [255, 0, 127, 0, 0, 255, 127, 0]
        );
        f.pitch = 40.;
        f.yaw = -17.5;
        conf.direct_gaze = !conf.direct_gaze;
        assert_eq!(
            mapper.map(&f, &conf, DT)[..8],
            [0, 127, 0, 255, 127, 0, 0, 255]
        );
        f.flags = 3;
        assert_eq!(mapper.map(&f, &conf, DT), [0; 102]);
    }

    #[test]
    fn wink_and_smoothing_do_not_leak_across_tracking_loss() {
        let mut f = face_frame();
        let mut mapper = Mapper::default();
        let conf = Settings {
            smoothing_ms: 10,
            wink_latch: true,
            ..Settings::default()
        };
        f.weights[5] = 1.;
        f.weights[50] = 1.;
        assert_eq!(mapper.map(&f, &conf, DT)[8..10], [0, 255]);
        f.weights[5] = 0.5;
        f.weights[12] = 0.5;
        f.weights[50] = 0.;
        let k = mapper.map(&f, &conf, DT);
        assert_eq!(k[8..10], [0, 255]);
        assert_eq!(k[36], 93);
        f.flags = 2;
        assert_eq!(mapper.map(&f, &conf, DT), [0; 102]);
        f.flags = 3;
        assert_eq!(mapper.map(&f, &conf, DT)[8..10], [127, 127]);
        f.weights[50] = 1.;
        assert_eq!(mapper.map(&f, &conf, Duration::from_millis(250))[36], 255);
        f.flags = 1;
        assert_eq!(mapper.map(&f, &conf, DT)[36], 0);
    }
}
