//! Importable example of a typed input, and a hand pose while held.
#![cfg_attr(target_arch = "wasm32", no_std)]
mod sdk;
use sdk::{Frame, Gesture, Output, RIGHT};
sdk::export!(
    Relay,
    2,
    r#"{"api":2,"id":"demo.relay","name":"手掌位姿示例","inputs":[{"id":"hold","name":"按住跟踪","kind":"button"}],"outputs":[{"id":"active","name":"跟踪中","kind":"button"},{"id":"palm","name":"右手掌","kind":"pose"}]}"#
);
struct Relay;
impl Gesture<2> for Relay {
    const INITIAL: Self = Self;
    fn recognize(&mut self, f: &Frame) -> [Output; 2] {
        let h = &f.hands[RIGHT];
        if f.inputs[0].active != 0 && h.has(1) {
            [Output::button(true), Output::pose(h.joints[0])]
        } else {
            [Output::OFF; 2]
        }
    }
}
