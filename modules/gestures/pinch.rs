//! One independent four-finger recognizer per hand. Thumb = joint 5.
#![cfg_attr(target_arch = "wasm32", no_std)]
mod sdk;
use sdk::{Frame, Gesture, Output, Vec3, sqrt};
sdk::export!(
    Pinches,
    12,
    r#"{
 "api": 2,
 "id": "psvrp.pinch",
 "name": "四指捏合",
 "settings": [
  {
   "id": "left_index_trigger",
   "name": "左手食指作为扳机",
   "type": "bool",
   "default": false
  },
  {
   "id": "left_middle_trigger",
   "name": "左手中指作为扳机",
   "type": "bool",
   "default": false
  },
  {
   "id": "left_ring_trigger",
   "name": "左手无名指作为扳机",
   "type": "bool",
   "default": false
  },
  {
   "id": "left_little_trigger",
   "name": "左手小指作为扳机",
   "type": "bool",
   "default": false
  },
  {
   "id": "right_index_trigger",
   "name": "右手食指作为扳机",
   "type": "bool",
   "default": false
  },
  {
   "id": "right_middle_trigger",
   "name": "右手中指作为扳机",
   "type": "bool",
   "default": false
  },
  {
   "id": "right_ring_trigger",
   "name": "右手无名指作为扳机",
   "type": "bool",
   "default": false
  },
  {
   "id": "right_little_trigger",
   "name": "右手小指作为扳机",
   "type": "bool",
   "default": false
  },
  {
   "id": "dead_mm",
   "name": "摇杆死区（毫米）",
   "type": "int",
   "min": 0,
   "max": 25,
   "default": 6
  },
  {
   "id": "travel_cm",
   "name": "摇杆满量程（厘米）",
   "type": "float",
   "min": 3,
   "max": 20,
   "default": 8
  },
  {
   "id": "index_enabled",
   "name": "启用食指",
   "type": "bool",
   "default": true
  },
  {
   "id": "middle_enabled",
   "name": "启用中指",
   "type": "bool",
   "default": true
  },
  {
   "id": "ring_enabled",
   "name": "启用无名指",
   "type": "bool",
   "default": true
  },
  {
   "id": "little_enabled",
   "name": "启用小指",
   "type": "bool",
   "default": true
  },
  {"id":"index_close_mm","name":"食指触发距离（毫米）","type":"int","min":12,"max":30,"default":22},
  {"id":"middle_close_mm","name":"中指触发距离（毫米）","type":"int","min":12,"max":30,"default":20},
  {"id":"ring_close_mm","name":"无名指触发距离（毫米）","type":"int","min":12,"max":30,"default":20},
  {"id":"little_close_mm","name":"小指触发距离（毫米）","type":"int","min":12,"max":30,"default":20},
  {"id":"release_gap_mm","name":"松开距离（+ 毫米）","type":"int","min":1,"max":15,"default":5},
  {"id":"rearm_gap_mm","name":"捏合重置距离（+ 毫米）","type":"int","min":1,"max":33,"default":3}
 ],
 "ui": {
  "hint": "左右手共用距离。松开和重置的数值分别加到各指的触发距离上。切换模式需重启串流。",
  "grid": {
   "columns": ["左手", "右手"],
   "labels": ["摇杆", "扳机"],
   "rows": [
    {"name":"食指捏合", "ids":["left_index_trigger","right_index_trigger"]},
    {"name":"中指捏合", "ids":["left_middle_trigger","right_middle_trigger"]},
    {"name":"无名指捏合", "ids":["left_ring_trigger","right_ring_trigger"]},
    {"name":"小指捏合", "ids":["left_little_trigger","right_little_trigger"]}
   ]
  }
 },
 "outputs": [
  {
   "id": "left_index",
   "name": "左手食指捏合",
   "kind": "pinch"
  },
  {
   "id": "left_middle",
   "name": "左手中指捏合",
   "kind": "pinch"
  },
  {
   "id": "left_ring",
   "name": "左手无名指捏合",
   "kind": "pinch"
  },
  {
   "id": "left_little",
   "name": "左手小指捏合",
   "kind": "pinch"
  },
  {
   "id": "index",
   "name": "右手食指捏合",
   "kind": "pinch"
  },
  {
   "id": "middle",
   "name": "右手中指捏合",
   "kind": "pinch"
  },
  {
   "id": "ring",
   "name": "右手无名指捏合",
   "kind": "pinch"
  },
  {
   "id": "little",
   "name": "右手小指捏合",
   "kind": "pinch"
  },
  {
   "id": "left_strength",
   "name": "左手食指力度",
   "kind": "trigger"
  },
  {
   "id": "left_movement",
   "name": "左手掌摇杆",
   "kind": "joystick"
  },
  {
   "id": "strength",
   "name": "右手食指力度",
   "kind": "trigger"
  },
  {
   "id": "movement",
   "name": "右手掌摇杆",
   "kind": "joystick"
  }
 ]
}"#
);

fn horizontal_forward(frame: &Frame) -> Vec3 {
    let [_, _, _, x, y, z, w, _] = frame.pose;
    // Rotate OpenXR's -Z forward, then drop pitch. Near vertical, use
    // the head's horizontal +X axis to recover a stable heading instead.
    let mut fx = -2. * (x * z + w * y);
    let mut fz = 2. * (x * x + y * y) - 1.;
    if fx * fx + fz * fz < 0.01 {
        fx = 2. * (x * z - w * y);
        fz = 2. * (y * y + z * z) - 1.;
    }
    let n = sqrt(fx * fx + fz * fz);
    Vec3(fx / n, 0., fz / n)
}

fn joystick(delta: Vec3, forward: Vec3, dead: f32, travel: f32) -> Output {
    let right = forward.cross(Vec3(0., 1., 0.));
    let x = delta.dot(right);
    let y = delta.dot(forward) - delta.1;
    // Scale the vector as a whole to preserve direction at the circular gate.
    let radius = sqrt(x * x + y * y);
    if radius <= dead {
        return Output::joystick(0., 0.);
    }
    let scale = ((radius - dead) / (travel - dead)).min(1.) / radius;
    Output::joystick(x * scale, y * scale)
}

struct Pinches([State; 2]);
impl Gesture<12> for Pinches {
    const INITIAL: Self = Self([State::INITIAL; 2]);
    fn recognize(&mut self, f: &Frame) -> [Output; 12] {
        let mut out = [Output::OFF; 12];
        for side in 0..2 {
            self.0[side].sample(f, side, &mut out);
        }
        out
    }
}

struct State {
    held: Option<usize>,
    opened: [u64; 4],
    until: [u64; 4],
    origin: Vec3,
    forward: Vec3,
    last: Vec3,
}
impl State {
    const INITIAL: Self = Self {
        held: None,
        opened: [0; 4],
        until: [0; 4],
        origin: Vec3(0., 0., 0.),
        last: Vec3(0., 0., 0.),
        forward: Vec3(0., 0., -1.),
    };
    fn sample(&mut self, f: &Frame, side: usize, out: &mut [Output; 12]) {
        let h = &f.hands[side];
        if !h.has(1 << 5) {
            *self = Self::INITIAL;
            return;
        }
        let now = f.sample_ns;
        // The SDK's f32 length approximation can put an exact 25 mm
        // separation just above the threshold. Allow 0.1 µm at boundaries.
        const EPS_M: f32 = 1e-7;
        let s = &f.settings;
        let close_mm = |i: usize| s[14 + i];
        let release = |i| (close_mm(i) + s[18]) / 1000. + EPS_M;
        let rearm = |i| (close_mm(i) + s[19]) / 1000. - EPS_M;
        let index_pinched = h.index_pinched_at(close_mm(0) / 1000. + EPS_M);
        let mut distances = [1.; 4];
        for (i, d) in distances.iter_mut().enumerate() {
            let tip = 10 + 5 * i;
            let distance = h.distance(5, tip);
            if !h.has(1 << tip) || !(0.001..=0.23).contains(&distance) || f.settings[10 + i] == 0. {
                self.opened[i] = 0;
                continue;
            }
            *d = distance;
            if distance >= rearm(i) && self.opened[i] == 0 {
                self.opened[i] = now;
            }
        }
        let extra = 8 + side * 2;
        if distances[0] < 1. {
            out[extra] = Output::trigger(h.strength);
        }
        let palm = h.point(0);
        // Keep the current finger through small distance fluctuations. A
        // second finger cannot steal it or generate an extra click.
        if let Some(i) = self.held {
            let d = distances[i];
            let early = i == 0 && h.strength < 0.45 && d > 23_f32.max(close_mm(0)) / 1000. + EPS_M;
            if d > release(i)
                || early
                || (i != 0 && index_pinched)
                || !h.has(1)
                || (palm - self.last).length() > 0.25
            {
                self.held = None;
                self.until[i] = now.saturating_add(60_000_000);
                self.opened[i] = if d >= rearm(i) && d < 1. { now } else { 0 };
            }
        }
        let mut nearest = 0;
        for i in 1..4 {
            if distances[i] < distances[nearest] {
                nearest = i;
            }
        }
        let i = self.held.unwrap_or(nearest);
        let d = distances[i];
        if d >= 1. {
            return;
        }
        let distinct = distances
            .iter()
            .enumerate()
            .all(|(j, v)| j == i || *v > d + 0.004);
        let closed = if i == 0 {
            index_pinched
        } else {
            d <= close_mm(i) / 1000. + EPS_M && !index_pinched
        };
        if self.held.is_none()
            && closed
            && distinct
            && h.has(1)
            && self.opened[i] != 0
            && now.saturating_sub(self.opened[i]) >= 25_000_000
            && now >= self.until[i]
        {
            self.held = Some(i);
            self.origin = palm;
            self.forward = horizontal_forward(f);
        }
        // Approaching the thumb is not a click. Keep the open state until
        // the distance, strength and finger identity agree, even when they
        // arrive on different frames. Don't let another already-closed
        // finger take over when the held finger releases.
        if self.held.is_some() || !h.has(1) {
            for (j, dist) in distances.iter().enumerate() {
                if *dist < rearm(j) {
                    self.opened[j] = 0;
                }
            }
        }
        self.last = palm;
        let held = self.held == Some(i);
        let force = if i == 0 {
            h.strength.clamp(0., 1.)
        } else {
            ((0.055 - d) / 0.043).clamp(0., 1.)
        };
        let touch = held || d <= 0.035;
        if !touch && force == 0. {
            return;
        }
        let mut axes = [0.; 2];
        if held {
            let stick = joystick(
                palm - self.origin,
                self.forward,
                f.settings[8] * 0.001,
                f.settings[9] * 0.01,
            );
            axes.copy_from_slice(&stick.values[..2]);
            if i == 1 {
                out[extra + 1] = stick;
            }
        }
        // Click, touch, force, x, y. Never use pinch distance as a click
        // until the hand has opened after tracking recovery.
        out[side * 4 + i] = Output {
            active: 1,
            values: [
                held as u8 as f32,
                touch as u8 as f32,
                force,
                axes[0],
                axes[1],
                0.,
                0.,
            ],
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(ns: u64) -> Frame {
        let mut f = Frame::default();
        f.settings[8..14].copy_from_slice(&[6., 8., 1., 1., 1., 1.]);
        f.settings[14..20].copy_from_slice(&[22., 20., 20., 20., 5., 3.]);
        f.sample_ns = ns;
        f.pose[6] = 1.;
        for h in &mut f.hands {
            h.valid = 0x03ff_ffff;
            for j in [10, 15, 20, 25] {
                h.joints[j][0] = 0.07;
            }
        }
        f
    }
    #[test]
    fn every_finger_releases_only_beyond_the_default_five_mm_gap() {
        for side in 0..2 {
            for i in 0..4 {
                let mut p = Pinches::INITIAL;
                p.process(&frame(1));
                let mut f = frame(33_000_000);
                let close = if i == 0 { 22. } else { 20. };
                f.hands[side].strength = 0.9;
                for (mm, expected) in [
                    (close + 0.1, 0.),
                    (close, 1.),
                    (close + 5., 1.),
                    (close + 5.1, 0.),
                ] {
                    f.hands[side].joints[10 + 5 * i][0] = mm / 1000.;
                    assert_eq!(
                        p.process(&f)[4 * side + i].values[0],
                        expected,
                        "side {side} finger {i} at {mm}"
                    );
                    f.sample_ns += 10_000_000;
                }
            }
        }
    }

    #[test]
    fn early_release_requires_both_low_strength_and_distance() {
        let mut p = Pinches::INITIAL;
        p.process(&frame(1));
        let mut f = frame(33_000_000);
        for (mm, strength, held) in [
            (22., 0.9, 1.),
            (23., 0.1, 1.),
            (24., 0.45, 1.),
            (24., 0.44, 0.),
        ] {
            f.hands[0].joints[10][0] = mm / 1000.;
            f.hands[0].strength = strength;
            assert_eq!(p.process(&f)[0].values[0], held);
            f.sample_ns += 10_000_000;
        }
    }

    #[test]
    fn each_finger_uses_its_own_trigger_and_both_offsets() {
        let triggers = [18., 20., 22., 24.];
        for (finger, close) in triggers.into_iter().enumerate() {
            let mut p = Pinches::INITIAL;
            let mut f = frame(1);
            f.settings[14..18].copy_from_slice(&triggers);
            f.settings[18..20].copy_from_slice(&[4., 6.]);
            f.hands[0].strength = 0.9;
            // Release at +4, then stay disarmed until the finger reaches +6.
            for (ms, offset, held) in [
                (0, 10., 0.),
                (24, 0., 0.),
                (25, 0.1, 0.),
                (30, 0., 1.),
                (40, 4., 1.),
                (50, 5., 0.),
                (120, 0., 0.),
                (130, 6., 0.),
                (155, 0., 1.),
                (165, 6., 0.),
                (224, 0., 0.),
                (225, 0., 1.),
            ] {
                f.sample_ns = 1 + ms * 1_000_000u64;
                f.hands[0].joints[10 + 5 * finger][0] = (close + offset) / 1000.;
                assert_eq!(
                    p.process(&f)[finger].values[0],
                    held,
                    "finger {finger} at {ms} ms"
                );
            }
        }
    }

    #[test]
    fn approaching_through_22mm_does_not_disarm_any_finger() {
        for finger in 0..4 {
            let mut p = Pinches::INITIAL;
            p.process(&frame(1));
            let mut f = frame(33_000_000);
            let tip = 10 + 5 * finger;
            f.hands[0].joints[tip][0] = 0.022;
            assert_eq!(p.process(&f)[finger].values[0], 0.);
            f.sample_ns += 11_000_000;
            f.hands[0].joints[tip][0] = if finger == 0 { 0.014 } else { 0.018 };
            assert_eq!(p.process(&f)[finger].values[0], 1., "finger {finger}");
        }
    }
    #[test]
    fn index_strength_can_arrive_after_close_distance() {
        let mut p = Pinches::INITIAL;
        p.process(&frame(1));
        let mut f = frame(33_000_000);
        f.hands[1].joints[10][0] = 0.019;
        assert_eq!(p.process(&f)[4].values[0], 0.);
        f.sample_ns += 11_000_000;
        f.hands[1].strength = 0.9;
        assert_eq!(p.process(&f)[4].values[0], 1.);
    }
    #[test]
    fn ambiguous_approach_can_resolve_without_a_second_open() {
        let mut p = Pinches::INITIAL;
        p.process(&frame(1));
        let mut f = frame(33_000_000);
        f.hands[0].joints[15][0] = 0.018;
        f.hands[0].joints[20][0] = 0.019;
        assert!(p.process(&f)[..4].iter().all(|s| s.values[0] == 0.));
        f.sample_ns += 11_000_000;
        f.hands[0].joints[20][0] = 0.032;
        assert_eq!(p.process(&f)[1].values[0], 1.);
    }
    #[test]
    fn resting_finger_cannot_take_over_after_release() {
        let mut p = Pinches::INITIAL;
        p.process(&frame(1));
        let mut f = frame(33_000_000);
        f.hands[0].joints[15][0] = 0.012;
        assert_eq!(p.process(&f)[1].values[0], 1.);
        f.sample_ns += 11_000_000;
        f.hands[0].joints[20][0] = 0.016;
        assert_eq!(p.process(&f)[1].values[0], 1.);
        f.sample_ns += 11_000_000;
        f.hands[0].joints[15][0] = 0.06;
        assert!(p.process(&f)[..4].iter().all(|s| s.values[0] == 0.));
    }
    #[test]
    fn every_finger_can_click_move_and_release() {
        for i in 0..4 {
            let mut p = Pinches::INITIAL;
            p.process(&frame(1));
            let mut f = frame(33_000_000);
            f.hands[0].joints[10 + 5 * i][0] = 0.012;
            let a = p.process(&f);
            assert_eq!(a[i].values[0], 1.);
            assert_eq!(a[i + 4].active, 0);
            f.hands[0].joints[0][0] = 0.09;
            assert_eq!(p.process(&f)[i].values[3], 1.);
            f.hands[0].valid = 0;
            assert_eq!(p.process(&f)[i], Output::OFF);
            f.hands[0].valid = 0x03ff_ffff;
            assert_eq!(p.process(&f)[i].values[0], 0.);
        }
    }
    #[test]
    fn heading_and_origin_are_frozen_until_release() {
        for pitch in [0_f32, 55., -60., 90., -90.] {
            let mut p = Pinches::INITIAL;
            p.process(&frame(1));
            let mut f = frame(33_000_000);
            f.hands[1].joints[15][0] = 0.012;
            let (sp, cp) = (pitch.to_radians() * 0.5).sin_cos();
            let k = std::f32::consts::FRAC_1_SQRT_2;
            f.pose[3..7].copy_from_slice(&[k * sp, -k * cp, k * sp, k * cp]);
            assert_eq!(p.process(&f)[5].values[3..5], [0., 0.]);
            f.pose[3..7].copy_from_slice(&[0., 0., 0., 1.]);
            for (position, x, y) in [
                ([0.004, 0., 0.], 0., 0.),
                ([0.043, 0., 0.], 0., 0.5),
                ([0., -0.043, 0.], 0., 0.5),
                ([0., 0.12, 0.09], 0.6, -0.8),
            ] {
                f.sample_ns += 10_000_000;
                f.hands[1].joints[0][..3].copy_from_slice(&position);
                let v = p.process(&f)[5].values;
                assert!((v[3] - x).abs() < 1e-5 && (v[4] - y).abs() < 1e-5);
            }
            f.sample_ns += 10_000_000;
            f.hands[1].joints[15][0] = 0.025;
            assert_eq!(p.process(&f)[5].values[0], 1.);
            f.sample_ns += 10_000_000;
            f.hands[1].joints[15][0] = 0.04;
            assert_eq!(p.process(&f)[5].values[0], 0.);
            f.sample_ns += 70_000_000;
            f.hands[1].joints[15][0] = 0.012;
            let v = p.process(&f)[5].values;
            assert_eq!([v[0], v[3], v[4]], [1., 0., 0.]);
        }
    }
    #[test]
    fn ambiguous_pinch_has_no_click() {
        let mut p = Pinches::INITIAL;
        p.process(&frame(1));
        let mut f = frame(33_000_000);
        f.hands[0].joints[20][0] = 0.014;
        f.hands[0].joints[25][0] = 0.015;
        assert!(p.process(&f).iter().all(|s| s.values[0] == 0.));
    }
}
