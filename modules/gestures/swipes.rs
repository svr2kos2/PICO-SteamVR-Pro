//! Independent left and right two-finger strokes. Outputs are button pulses with no target binding.
#![cfg_attr(target_arch = "wasm32", no_std)]

mod sdk;
use sdk::{Frame, Gesture, Hand, LEFT, Output, RIGHT, Vec3, sqrt};

sdk::export!(
    Swipes,
    4,
    r#"{"api":2,"id":"psvrp.swipes","name":"双指滑动","outputs":[{"id":"down","name":"左手双指下滑","kind":"button"},{"id":"up","name":"左手双指上滑","kind":"button"},{"id":"right_down","name":"右手双指下滑","kind":"button"},{"id":"right_up","name":"右手双指上滑","kind":"button"}]}"#
);

const N: usize = 64;
const MS: u64 = 1_000_000;
const REQUIRED: u32 = 3 | (9 << 7) | (9 << 12) | (9 << 17) | (9 << 22);

#[derive(Clone, Copy)]
struct Stroke {
    ns: u64,
    palm: Vec3,
    tip: f32,
    up: bool,
}

struct Swipes([Motion; 2]);
impl Gesture<4> for Swipes {
    const INITIAL: Self = Self([Motion::INITIAL; 2]);
    fn recognize(&mut self, frame: &Frame) -> [Output; 4] {
        let [down, up] = self.0[LEFT].step(frame, LEFT);
        let [right_down, right_up] = self.0[RIGHT].step(frame, RIGHT);
        [down, up, right_down, right_up]
    }
}
struct Motion {
    history: [Stroke; N],
    cursor: usize,
    count: usize,
    two_frames: u32,
    confirmed: u64,
    last_ns: u64,
    cooldown: u64,
    until: [u64; 2],
}

impl Motion {
    const INITIAL: Self = Self {
        history: [Stroke {
            ns: 0,
            palm: Vec3(0.0, 0.0, 0.0),
            tip: 0.0,
            up: false,
        }; N],
        cursor: 0,
        count: 0,
        two_frames: 0,
        confirmed: 0,
        last_ns: 0,
        cooldown: 0,
        until: [0; 2],
    };

    fn step(&mut self, frame: &Frame, side: usize) -> [Output; 2] {
        let ns = frame.sample_ns;
        let hand = &frame.hands[side];
        if ns < self.last_ns || ns - self.last_ns > 95 * MS || !hand.has(REQUIRED) {
            self.reset_stroke();
            self.until = [0; 2];
        }
        if ns != self.last_ns && hand.has(REQUIRED) {
            self.sample(frame, hand, ns, side);
        }
        self.last_ns = ns;
        self.until.map(|until| Output::button(ns < until))
    }
}

// Head-local +Z projected onto the horizontal plane, in tracking space.
fn heading(frame: &Frame) -> Vec3 {
    let [_, _, _, x, y, z, w, _] = frame.pose;
    let bx = 2.0 * (w * y + x * z);
    let bz = 1.0 - 2.0 * (x * x + y * y);
    let n = sqrt(bx * bx + bz * bz);
    if n > 0.1 {
        Vec3(bx / n, 0.0, bz / n)
    } else {
        Vec3(0.0, 0.0, 1.0)
    }
}

impl Motion {
    fn reset_stroke(&mut self) {
        self.count = 0;
        self.two_frames = 0;
        self.confirmed = 0;
    }

    fn sample(&mut self, frame: &Frame, h: &Hand, ns: u64, side: usize) {
        if ns < self.cooldown || h.index_pinched() {
            self.reset_stroke();
            return;
        }
        let palm = h.point(0);
        let wrist = h.point(1);
        let (a, b) = if side == LEFT { (22, 7) } else { (7, 22) };
        let normal = (h.point(a) - wrist).cross(h.point(b) - wrist);
        let length = normal.length();
        if length < 0.0005 {
            self.reset_stroke();
            return;
        }
        let reach = |base| {
            let size = h.distance(base, 1);
            if size > 0.025 && size < 0.16 {
                h.distance(base + 3, 1) / size
            } else {
                -1.0
            }
        };
        let middle = reach(12);
        if reach(7) < 1.48
            || middle < 0.0
            || !(0.0..=1.35).contains(&reach(17))
            || !(0.0..=1.35).contains(&reach(22))
        {
            self.reset_stroke();
            return;
        }
        let last = self.history[(self.cursor + N - 1) % N];
        if self.count > 0 && (ns - last.ns > 65 * MS || (palm - last.palm).length() > 0.075) {
            self.reset_stroke();
        }
        // Permit a brief middle-finger occlusion on a downward wrist turn
        // only after at least three frames clearly showed two fingers.
        if middle >= 1.45 {
            self.two_frames = self.two_frames.saturating_add(1);
            if self.two_frames >= 3 {
                self.confirmed = ns;
            }
        } else {
            self.two_frames = 0;
        }
        let facing = if normal.1.abs() >= 0.55 * length {
            normal.1
        } else {
            normal.dot(heading(frame))
        };
        let up = facing > 0.0;
        if facing.abs() < 0.55 * length
            || (self.two_frames == 0
                && (up || self.confirmed == 0 || ns - self.confirmed > 340 * MS))
        {
            self.count = 0;
            return;
        }
        let index = h.point(10).1;
        let tip = if up {
            (index + h.point(15).1) * 0.5
        } else {
            index
        };
        if self.count > 0 && last.up != up {
            self.count = 0;
        }
        self.history[self.cursor] = Stroke { ns, palm, tip, up };
        self.cursor = (self.cursor + 1) % N;
        self.count = (self.count + 1).min(N);
        let mut previous = palm;
        let mut walk = 0.0;
        for n in 2..=self.count {
            let start = self.history[(self.cursor + N - n) % N];
            if ns - start.ns > 480 * MS {
                break;
            }
            walk += (previous - start.palm).length();
            previous = start.palm;
            if n < 6 || ns - start.ns < 75 * MS {
                continue;
            }
            let delta = palm - start.palm;
            let sign = if up { 1.0 } else { -1.0 };
            let dy = sign * delta.1;
            let dt = sign * (tip - start.tip);
            let side = sqrt(delta.0 * delta.0 + delta.2 * delta.2);
            let straight = dy >= 0.05
                && dt >= 0.04
                && 0.6 * dy + 0.4 * dt >= 0.085
                && side <= 0.85 * dy
                && walk <= 1.8 * dy;
            let arc = dy >= 0.03
                && dt >= 0.09
                && 0.4 * dy + 0.6 * dt >= 0.076
                && side <= 0.9 * dt
                && walk <= 1.6 * dt;
            if straight || arc {
                self.until[usize::from(up)] = ns + 100 * MS;
                self.cooldown = ns + 450 * MS;
                self.reset_stroke();
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(i: u64, up: bool) -> Frame {
        let mut frame = Frame {
            sample_ns: (1000 + 12 * i) * MS,
            ..Frame::default()
        };
        frame.pose[6] = 1.0;
        let h = &mut frame.hands[LEFT];
        h.valid = 0x3ff_ffff;
        let side = if up { -1.0 } else { 1.0 };
        let y = 1.0 - side * 0.009 * i as f32;
        for j in &mut h.joints {
            j[1] = y;
            j[6] = 1.0;
        }
        for i in 0..4 {
            let base = 7 + i * 5;
            let x = (1.5 - i as f32) * 0.02 * side;
            h.joints[base][0] = x;
            h.joints[base][2] = -0.07;
            h.joints[base + 3][0] = x;
            h.joints[base + 3][2] = if i < 2 { -0.15 } else { -0.06 };
        }
        frame
    }

    #[test]
    fn mirrored_right_strokes_are_independent() {
        for up in [false, true] {
            let mut state = Swipes::INITIAL;
            for i in 0..=10 {
                let mut f = sample(i, up);
                f.hands.swap(LEFT, RIGHT);
                for j in &mut f.hands[RIGHT].joints {
                    j[0] = -j[0];
                }
                let out = state.process(&f);
                assert_eq!(out[..2], [Output::OFF; 2]);
                assert_eq!(out[2 + usize::from(up)], Output::button(i == 10));
            }
        }
    }
    #[test]
    fn one_pulse_per_stroke() {
        for up in [false, true] {
            let mut state = Swipes::INITIAL;
            let mut pressed = Vec::new();
            for i in 0..35 {
                let result = state.process(&sample(i, up));
                assert_eq!(result[usize::from(!up)], Output::OFF);
                if result[usize::from(up)] == Output::button(true) {
                    pressed.push(i);
                }
            }
            assert_eq!(pressed, (10..19).collect::<Vec<_>>());
        }
    }

    #[test]
    fn toward_and_away_use_the_head_yaw() {
        for up in [false, true] {
            let mut aligned = Swipes::INITIAL;
            let mut turned = Swipes::INITIAL;
            for i in 0..=10 {
                let mut f = sample(i, up);
                // Rotate the wrist by 90° about +X so its normal is ±Z.
                for j in &mut f.hands[LEFT].joints {
                    j[1] -= j[2];
                    j[2] = 0.0;
                }
                let result = aligned.process(&f);
                if i == 10 {
                    assert_eq!(result[usize::from(up)], Output::button(true));
                }
                f.pose[4] = core::f32::consts::FRAC_1_SQRT_2;
                f.pose[6] = core::f32::consts::FRAC_1_SQRT_2;
                assert_eq!(turned.process(&f), [Output::OFF; 4]);
            }
        }
    }

    #[test]
    fn downward_turn_can_bridge_a_brief_middle_occlusion() {
        for confirmed in [false, true] {
            let mut state = Swipes::INITIAL;
            for i in 0..=10 {
                let mut f = sample(i, false);
                if !confirmed || i >= 3 {
                    f.hands[LEFT].joints[15][2] = -0.06;
                }
                let result = state.process(&f);
                assert_eq!(result[0], Output::button(confirmed && i == 10));
            }
        }
    }

    #[test]
    fn invalid_posture_and_gaps_never_trigger() {
        for mode in 0..6 {
            let mut state = Swipes::INITIAL;
            for i in 0..24 {
                let mut f = sample(i, false);
                let h = &mut f.hands[LEFT];
                match mode {
                    0 => h.joints[20][2] = -0.15,
                    1 => h.valid &= !(1 << 15),
                    2 => f.sample_ns += (i / 6) * 80 * MS,
                    3 => {
                        if i % 6 == 0 {
                            f.flags = sdk::RESET;
                        }
                    }
                    4 => h.joints[0][1] = 1.0 + 0.009 * i as f32,
                    _ => {
                        h.joints[5] = h.joints[10];
                        h.joints[5][0] += 0.01;
                    }
                }
                assert_eq!(state.process(&f), [Output::OFF; 4]);
            }
        }
    }

    #[test]
    fn a_reset_ends_a_pulse() {
        let mut state = Swipes::INITIAL;
        for i in 0..=10 {
            state.process(&sample(i, true));
        }
        let mut f = sample(11, true);
        f.flags = sdk::RESET;
        assert_eq!(state.process(&f), [Output::OFF; 4]);
    }
}
