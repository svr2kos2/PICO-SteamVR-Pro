//! Experiments are session-local to the core. Never modify stored user preferences.
use serde::{Deserialize, Serialize};

pub const BUFFER: u32 = 1;
pub const SCHEDULING: u32 = 2;
pub const PHASE: u32 = 4;
pub const VULKAN: u32 = 8;
pub const STEREO: u32 = 16;
pub const UDP: u32 = 32;

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub flags: u32,
    pub gaze_steps: u8,
    pub phase_target_us: i32,
    pub abr: u8,
}

impl Settings {
    pub fn validate(self) -> Result<(), String> {
        if self.flags & !(BUFFER | SCHEDULING | PHASE | VULKAN | STEREO | UDP) != 0
            || self.gaze_steps > 2
            || self.abr > 2
            || !(-4000..=4000).contains(&self.phase_target_us)
            || (self.flags & STEREO != 0 && self.flags & UDP != 0)
        {
            return Err("实验参数超出范围，双眼流水线与 UDP 不能同时启用。".into());
        }
        Ok(())
    }

    pub fn driver_word(self) -> u32 {
        (self.flags & (BUFFER | SCHEDULING | PHASE)) | (u32::from(self.gaze_steps) << 8)
    }
}

#[test]
fn lab_settings_are_opt_in_and_bounded() {
    let mut s = Settings::default();
    assert_eq!(s.driver_word(), 0);
    s.flags = STEREO | UDP;
    assert!(s.validate().is_err());
    s.flags = VULKAN | PHASE;
    s.gaze_steps = 2;
    assert!(s.validate().is_ok());
    assert_eq!(s.driver_word(), 516);
    s.gaze_steps = 3;
    assert!(s.validate().is_err());
    s.gaze_steps = 0;
    s.phase_target_us = i32::MIN;
    assert!(s.validate().is_err());
}
