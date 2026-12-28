//! Importable example. Pinch the right ring finger and tilt the wrist.
#![cfg_attr(target_arch = "wasm32", no_std)]

mod sdk;
use sdk::{Frame, Gesture, Output, RIGHT};

sdk::export!(
    Tilt,
    1,
    r#"{"api":2,"id":"demo.tilt","name":"手腕倾斜示例","outputs":[{"id":"tilt","name":"右手垂直倾斜","kind":"joystick"}]}"#
);

struct Tilt {
    armed: bool,
    held: bool,
}

impl Gesture<1> for Tilt {
    const INITIAL: Self = Self {
        armed: false,
        held: false,
    };

    fn recognize(&mut self, frame: &Frame) -> [Output; 1] {
        let h = &frame.hands[RIGHT];
        // Wrist, thumb tip, index tip, middle knuckle and tip, ring finger tip.
        if !h.has((1 << 1) | (1 << 5) | (1 << 10) | (1 << 12) | (1 << 15) | (1 << 20))
            || h.index_pinched()
            || h.distance(5, 15) < 0.032
        {
            *self = Self::INITIAL;
            return [Output::OFF];
        }
        let gap = h.distance(5, 20);
        if gap >= 0.032 {
            self.armed = true;
        }
        self.held = if self.held {
            gap >= 0.001 && gap <= 0.028
        } else {
            self.armed && (0.001..=0.019).contains(&gap)
        };
        if !self.held {
            return [Output::OFF];
        }
        self.armed = false;
        let wrist_to_knuckle = h.point(12) - h.point(1);
        let length = wrist_to_knuckle.length();
        if length < 0.025 {
            *self = Self::INITIAL;
            return [Output::OFF];
        }
        // Dead zone around horizontal. A stationary wrist keeps the axis engaged.
        let tilt = wrist_to_knuckle.1 / length;
        [Output::joystick(
            0.,
            tilt.signum() * (tilt.abs() - 0.15).max(0.0) * 2.0,
        )]
    }
}

#[cfg(test)]
#[test]
fn tilt_requires_a_fresh_ring_pinch() {
    let mut state = Tilt::INITIAL;
    let mut f = Frame::default();
    let h = &mut f.hands[RIGHT];
    h.valid = 0x3ff_ffff;
    h.joints[10][0] = 0.08;
    h.joints[15][0] = 0.07;
    h.joints[20][0] = 0.01;
    h.joints[12][2] = -0.08;
    assert_eq!(state.process(&f), [Output::OFF]);
    f.hands[RIGHT].joints[20][0] = 0.04;
    assert_eq!(state.process(&f), [Output::OFF]);
    f.hands[RIGHT].joints[20][0] = 0.01;
    assert_eq!(state.process(&f), [Output::joystick(0., 0.0)]);
    for y in [-0.08_f32, 0.08] {
        f.hands[RIGHT].joints[12][1] = y;
        assert_eq!(state.process(&f), [Output::joystick(0., y.signum())]);
    }
    f.flags = sdk::RESET;
    assert_eq!(state.process(&f), [Output::OFF]);
}
