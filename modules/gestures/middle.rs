//! Middle pinch anchors a virtual joystick in tracking space.
#![cfg_attr(target_arch = "wasm32", no_std)]

mod sdk;
use sdk::{Frame, Gesture, LEFT, Output, RIGHT, Vec3, sqrt};

sdk::export!(
    Middle,
    4,
    r#"{"api":2,"id":"psvrp.middle","name":"中指捏合","outputs":[{"id":"pinch","name":"右手中指捏合","kind":"button"},{"id":"movement","name":"右手掌摇杆","kind":"joystick"},{"id":"left_pinch","name":"左手中指捏合","kind":"button"},{"id":"left_movement","name":"左手掌摇杆","kind":"joystick"}]}"#
);

const DEAD_ZONE: f32 = 0.006;
const FULL_THROW: f32 = 0.080;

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

fn joystick(delta: Vec3, forward: Vec3) -> Output {
    let right = forward.cross(Vec3(0., 1., 0.));
    let x = delta.dot(right);
    let y = delta.dot(forward) - delta.1;
    // Scale the vector as a whole to preserve direction at the circular gate.
    let radius = sqrt(x * x + y * y);
    if radius <= DEAD_ZONE {
        return Output::joystick(0., 0.);
    }
    let scale = ((radius - DEAD_ZONE) / (FULL_THROW - DEAD_ZONE)).min(1.) / radius;
    Output::joystick(x * scale, y * scale)
}

struct Middle([Stick; 2]);

impl Gesture<4> for Middle {
    const INITIAL: Self = Self([Stick::INITIAL; 2]);

    fn recognize(&mut self, frame: &Frame) -> [Output; 4] {
        let [pinch, movement] = self.0[RIGHT].sample(frame, RIGHT);
        let [left_pinch, left_movement] = self.0[LEFT].sample(frame, LEFT);
        [pinch, movement, left_pinch, left_movement]
    }
}

struct Stick {
    last: u64,
    opened: u64,
    armed: bool,
    held: bool,
    origin: Vec3,
    forward: Vec3,
    last_palm: Vec3,
}

impl Stick {
    const INITIAL: Self = Self {
        last: 0,
        opened: 0,
        armed: false,
        held: false,
        origin: Vec3(0., 0., 0.),
        forward: Vec3(0., 0., -1.),
        last_palm: Vec3(0., 0., 0.),
    };

    fn sample(&mut self, frame: &Frame, side: usize) -> [Output; 2] {
        let h = &frame.hands[side];
        let ns = frame.sample_ns;
        if ns <= self.last || ns - self.last > 95_000_000 {
            *self = Self::INITIAL;
        }
        // Thumb, index, middle tips and palm. The hand's strength field refers
        // to the index finger only, so use distinct-finger geometry for middle.
        if !h.has(1 | (1 << 5) | (1 << 10) | (1 << 15)) || h.index_pinched() {
            *self = Self::INITIAL;
            return [Output::OFF; 2];
        }
        self.last = ns;
        let index = h.distance(5, 10);
        let middle = h.distance(5, 15);
        if !(0.001..=0.230).contains(&index) || !(0.001..=0.230).contains(&middle) {
            *self = Self::INITIAL;
            return [Output::OFF; 2];
        }
        let previous = self.held;
        if self.held {
            // Hysteresis avoids chattering when the palm starts moving.
            self.held = middle <= 0.030 && index > middle + 0.004;
        } else if middle <= 0.020 {
            self.held = self.armed && index > middle + 0.008;
            self.armed = false;
            self.opened = 0;
        } else if index >= 0.027 && middle >= 0.027 {
            if self.opened == 0 {
                self.opened = ns;
            }
            self.armed |= ns - self.opened >= 25_000_000;
        } else {
            self.opened = 0;
        }
        if !self.held {
            return [Output::OFF; 2];
        }
        let palm = h.point(0);
        if !previous {
            self.origin = palm;
            self.forward = horizontal_forward(frame);
        } else if (palm - self.last_palm).length() > 0.25 {
            // A tracking jump must not turn into a full-scale deflection.
            *self = Self::INITIAL;
            return [Output::OFF; 2];
        }
        self.last_palm = palm;
        [
            Output::button(true),
            joystick(palm - self.origin, self.forward),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn center() -> [Output; 4] {
        [
            Output::button(true),
            Output::joystick(0., 0.),
            Output::OFF,
            Output::OFF,
        ]
    }

    fn sample(ms: u64, index: f32, middle: f32) -> Frame {
        let mut f = Frame {
            sample_ns: ms * 1_000_000,
            pose: [0., 1.6, 0., 0., 0., 0., 1., 0.064],
            ..Frame::default()
        };
        let h = &mut f.hands[RIGHT];
        h.valid = 0x3ff_ffff;
        h.joints[10][0] = index * 0.001;
        h.joints[15][0] = middle * 0.001;
        f
    }

    fn pinch(ms: u64, position: [f32; 3]) -> Frame {
        let mut f = sample(ms, 50., 15.);
        f.hands[RIGHT].joints[0][..3].copy_from_slice(&position);
        f
    }

    fn check_axes(out: [Output; 4], x: f32, y: f32) {
        assert_eq!(out[2..], [Output::OFF; 2]);
        assert_eq!(out[0], Output::button(true));
        assert_eq!(out[1].active, 1);
        assert_eq!(out[1].values[2..], [0.; 5]);
        for (actual, expected) in out[1].values.into_iter().zip([x, y]) {
            assert!(
                (actual - expected).abs() < 0.00001,
                "{actual} != {expected}"
            );
        }
    }

    fn armed() -> Middle {
        let mut state = Middle::INITIAL;
        for i in 1..=4 {
            assert_eq!(state.process(&sample(10 * i, 50., 50.)), [Output::OFF; 4]);
        }
        state
    }

    #[test]
    fn open_first_and_release_hysteresis() {
        let mut state = Middle::INITIAL;
        assert_eq!(state.process(&sample(1, 50., 12.)), [Output::OFF; 4]);
        let mut state = armed();
        for (t, d, on) in [
            (50, 19., true),
            (60, 26., true),
            (70, 31., false),
            (80, 17., false),
        ] {
            assert_eq!(
                state.process(&sample(t, 50., d)),
                if on { center() } else { [Output::OFF; 4] }
            );
        }
    }

    #[test]
    fn reject_index_and_ambiguous_contact() {
        for (index, middle) in [(13., 12.), (24., 18.), (19., 11.), (50., 0.)] {
            assert_eq!(
                armed().process(&sample(50, index, middle)),
                [Output::OFF; 4]
            );
        }
    }

    #[test]
    fn loss_and_reset_require_a_fresh_open_hand() {
        for mode in 0..7 {
            let mut state = armed();
            assert_eq!(state.process(&pinch(50, [0.; 3])), center());
            check_axes(state.process(&pinch(60, [0.08, 0., 0.])), 1., 0.);
            let mut f = pinch(70, [0.08, 0., 0.]);
            match mode {
                0 => f.flags = sdk::RESET,
                1 => f.hands[RIGHT].valid &= !(1 << 15),
                2 => f.sample_ns += 100_000_000,
                3 => f.hands[RIGHT].joints[10][0] = 0.012,
                4 => f.hands[RIGHT].valid &= !1,
                5 => f.hands[RIGHT].joints[0][0] = 0.5,
                _ => f.hands[RIGHT].valid = 0,
            }
            assert_eq!(state.process(&f), [Output::OFF; 4]);
            f = pinch(f.sample_ns / 1_000_000 + 10, [0.08, 0., 0.]);
            assert_eq!(state.process(&f), [Output::OFF; 4]);
        }
    }

    #[test]
    fn right_forward_and_down_are_positive() {
        for (position, x, y) in [
            ([0.043, 0., 0.], 0.5, 0.),
            ([-0.043, 0., 0.], -0.5, 0.),
            ([0., 0., -0.043], 0., 0.5),
            ([0., 0., 0.043], 0., -0.5),
            ([0., 0.043, 0.], 0., -0.5),
            ([0., -0.043, 0.], 0., 0.5),
            ([0., 0.043, -0.043], 0., 0.),
            ([0., -0.04, -0.04], 0., 1.),
        ] {
            let mut s = armed();
            assert_eq!(s.process(&pinch(50, [0.; 3])), center());
            check_axes(s.process(&pinch(60, position)), x, y);
        }
    }

    #[test]
    fn radial_dead_zone_and_circular_limit() {
        let mut s = armed();
        for (i, p) in [
            [0.; 3],
            [-0.003, 0.002, 0.002],
            [0.006, 0., 0.],
            [0., 0., -0.005],
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(s.process(&pinch(50 + i as u64 * 10, p)), center());
        }
        check_axes(s.process(&pinch(90, [0.08, 0., 0.])), 1., 0.);
        check_axes(s.process(&pinch(100, [0.18, 0., 0.])), 1., 0.);
        check_axes(s.process(&pinch(110, [0.09, 0.12, 0.])), 0.6, -0.8);
        assert_eq!(s.process(&pinch(120, [0.; 3])), center());
    }

    #[test]
    fn pinch_heading_ignores_pitch_and_later_head_motion() {
        for pitch in [0_f32, 55., -60., 90., -90.] {
            let mut s = armed();
            let mut start = pinch(50, [0.2, 1.1, -0.4]);
            // A right turn of 90 degrees points forward along +X, right along +Z.
            let (sp, cp) = (pitch.to_radians() * 0.5).sin_cos();
            let k = std::f32::consts::FRAC_1_SQRT_2;
            start.pose[3..7].copy_from_slice(&[k * sp, -k * cp, k * sp, k * cp]);
            assert_eq!(s.process(&start), center());
            // The head returns to neutral and translates, the hand stays put.
            for i in 0..100 {
                let mut held = pinch(60 + i * 10, [0.243, 1.1, -0.4]);
                held.pose[0] = i as f32 * 0.001;
                check_axes(s.process(&held), 0., 0.5);
            }
            check_axes(s.process(&pinch(1060, [0.2, 1.1, -0.357])), 0.5, 0.);
        }
    }

    #[test]
    fn release_and_repinch_reanchor_the_stick() {
        let mut s = armed();
        assert_eq!(s.process(&pinch(50, [0.; 3])), center());
        check_axes(s.process(&pinch(60, [0., 0., -0.08])), 0., 1.);
        for i in 7..=11 {
            assert_eq!(s.process(&sample(i * 10, 50., 50.)), [Output::OFF; 4]);
        }
        let mut start = pinch(120, [0.3, 1.1, -0.4]);
        start.pose[3..7].copy_from_slice(&[0., 1., 0., 0.]);
        assert_eq!(s.process(&start), center());
        check_axes(s.process(&pinch(130, [0.343, 1.1, -0.4])), -0.5, 0.);
    }
}
