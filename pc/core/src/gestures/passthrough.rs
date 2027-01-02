//! Convert continuous input into passthrough detents. Position is
//! kept separately from displayed background opacity, including the plateaus.
use crate::settings::Passthrough;

/// Keep the user's dial range separate from the capability to show a segmented
/// image. Losing segmentation must never turn arm-only travel into room opacity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Environment {
    pub(super) enabled: bool,
    pub(super) arms: bool,
    pub(super) segment: bool,
    pub(super) extended: bool,
    pub protect_overlay: bool,
}

impl Environment {
    pub fn new(pass: Passthrough, extended: bool, mask_ready: bool) -> Self {
        let arms = pass.enabled && pass.arms;
        Self {
            enabled: pass.enabled,
            arms,
            segment: arms && extended && mask_ready,
            extended,
            protect_overlay: pass.enabled && pass.protect_overlay && extended,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Stage {
    #[default]
    Off,
    Arms,
    Room,
}

pub(super) const SPAN: i32 = 5028;
const MARGIN: i32 = 25; // 0.5% hysteresis either side

// Above full room opacity, give protected overlays the same 10% interval
// as arms. Keep the actual position on reversal, including inside the band.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct OverlayDetent {
    travel: i32,
    pub pure: bool,
}

impl OverlayDetent {
    const WIDTH: i32 = 503;
    const END: i32 = Self::WIDTH + MARGIN;

    // Positive turns decrease passthrough. Return only travel below 100%.
    pub fn turn(&mut self, turns: i64) -> i64 {
        let next = i64::from(self.travel).saturating_sub(turns);
        self.travel = next.clamp(0, Self::END.into()) as i32;
        if self.travel >= Self::END {
            self.pure = true;
        } else if self.travel <= Self::WIDTH - MARGIN {
            self.pure = false;
        }
        -next.min(0)
    }

    pub fn step(&mut self, up: bool) {
        self.travel = if up { Self::END } else { 0 };
        self.pure = up;
    }
}

impl Stage {
    // Rebase a continuous control when changing profiles mid-turn. Turning
    // off arms in their dedicated interval must leave the room hidden.
    pub(super) fn position_for_room(amount: f32) -> f32 {
        let start = 779. / SPAN as f32;
        start + amount * (1. - start)
    }

    pub(super) fn update(&mut self, position: f32) -> f32 {
        const ARM: i32 = 251; // 5%
        const FADE: i32 = 754; // 15%
        let x = (position.clamp(0., 1.) * SPAN as f32).round() as i32;
        if x <= ARM - MARGIN || (*self == Self::Off && x < ARM + MARGIN) {
            *self = Self::Off;
            0.
        } else if x >= FADE + MARGIN || (*self == Self::Room && x > FADE - MARGIN) {
            *self = Self::Room;
            // Lab reserves one code for arms only and rounds background
            // opacity up. Keep the same first step and exact full endpoint.
            let opacity = (254 * (SPAN - x) as u32).div_ceil((SPAN - FADE - MARGIN) as u32);
            1. - opacity.min(254) as f32 / 255.
        } else {
            *self = Self::Arms;
            0.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lab_steps_endpoints_and_hysteresis_in_both_directions() {
        let mut stage = Stage::Off;
        for (x, expected) in [
            (0, Stage::Off),
            (275, Stage::Off),
            (276, Stage::Arms),
            (250, Stage::Arms),
            (226, Stage::Off),
            (503, Stage::Arms),
            (778, Stage::Arms),
            (779, Stage::Room),
            (SPAN, Stage::Room),
            (730, Stage::Room),
            (729, Stage::Arms),
            (0, Stage::Off),
        ] {
            let alpha = stage.update(x as f32 / SPAN as f32);
            assert_eq!(stage, expected, "travel={x}");
            assert_eq!(alpha > 0., expected == Stage::Room);
            assert_eq!(alpha == 1., x == SPAN);
        }
    }
}
