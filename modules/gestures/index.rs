//! Built-in pinch button and continuous PICO strength.
#![cfg_attr(target_arch = "wasm32", no_std)]
mod sdk;
use sdk::{Frame, Gesture, Hand, LEFT, Output, RIGHT};
sdk::export!(
    Index,
    4,
    r#"{"api":2,"id":"psvrp.index","name":"食指捏合","outputs":[{"id":"pinch","name":"右手食指捏合","kind":"button"},{"id":"strength","name":"右手食指力度","kind":"trigger"},{"id":"left_pinch","name":"左手食指捏合","kind":"button"},{"id":"left_strength","name":"左手食指力度","kind":"trigger"}]}"#
);

struct Index([Pinch; 2]);
impl Gesture<4> for Index {
    const INITIAL: Self = Self([Pinch::INITIAL; 2]);

    fn recognize(&mut self, f: &Frame) -> [Output; 4] {
        let [pinch, strength] = self.0[RIGHT].sample(&f.hands[RIGHT], f.sample_ns);
        let [left_pinch, left_strength] = self.0[LEFT].sample(&f.hands[LEFT], f.sample_ns);
        [pinch, strength, left_pinch, left_strength]
    }
}

struct Pinch {
    opened: u64,
    held: bool,
    until: u64,
}
impl Pinch {
    const INITIAL: Self = Self {
        opened: 0,
        held: false,
        until: 0,
    };
    fn sample(&mut self, h: &Hand, now: u64) -> [Output; 2] {
        let d = h.distance(5, 10);
        if !h.has((1 << 5) | (1 << 10)) || !(0.001..=0.23).contains(&d) {
            *self = Self::INITIAL;
            return [Output::OFF; 2];
        }
        if self.held {
            if d > 0.032 || (h.strength < 0.45 && d > 0.023) {
                self.held = false;
                self.until = now + 60_000_000;
                self.opened = now;
            }
        } else if h.index_pinched() {
            self.held = self.opened != 0
                && now.saturating_sub(self.opened) >= 25_000_000
                && now >= self.until;
            self.opened = 0;
        } else if d >= 0.027 && self.opened == 0 {
            self.opened = now;
        }
        [Output::button(self.held), Output::trigger(h.strength)]
    }
}
#[cfg(test)]
#[test]
fn needs_open_then_hysteresis() {
    let mut s = Index::INITIAL;
    let mut f = Frame::default();
    f.hands[RIGHT].valid = 0x03ff_ffff;
    for (i, (d, on)) in [
        (0.01, false),
        (0.04, false),
        (0.01, true),
        (0.022, true),
        (0.04, false),
        (0.01, false),
    ]
    .into_iter()
    .enumerate()
    {
        f.sample_ns = (i as u64 + 1) * 30_000_000;
        f.hands[RIGHT].joints[10][0] = d;
        assert_eq!(s.process(&f)[0], Output::button(on));
    }
}
