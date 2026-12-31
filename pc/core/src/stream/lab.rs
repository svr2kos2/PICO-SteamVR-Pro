//! Streaming defaults and per-process overrides. Never modify stored user preferences.
use serde::{Deserialize, Serialize};

pub const BUFFER: u32 = 1;
pub const SCHEDULING: u32 = 2;
pub const VULKAN: u32 = 8;
pub const STEREO: u32 = 16;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub flags: u32,
    pub gaze_steps: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            flags: BUFFER | SCHEDULING | VULKAN | STEREO,
            gaze_steps: 1, // One quarter of a gaze grid step.
        }
    }
}

impl Settings {
    pub fn validate(self) -> Result<(), String> {
        if self.flags & !(BUFFER | SCHEDULING | VULKAN | STEREO) != 0 || self.gaze_steps > 2 {
            return Err("实验参数超出支持范围。".into());
        }
        Ok(())
    }

    pub fn driver_word(self) -> u32 {
        (self.flags & (BUFFER | SCHEDULING)) | (u32::from(self.gaze_steps) << 8)
    }
}

// One writer per TCP connection. XLB1 can only precede a complete video record.
pub(super) fn sync_opaque(
    writer: &mut impl std::io::Write,
    negotiated: bool,
    settings: Settings,
    sent: &mut bool,
) -> std::io::Result<()> {
    let enabled = settings.flags & VULKAN != 0;
    if negotiated && enabled != *sent {
        let mut cmd = *b"XLB1\0\0\0\0";
        cmd[7] = u8::from(enabled);
        writer.write_all(&cmd)?;
        *sent = enabled;
    }
    Ok(())
}

#[test]
fn opaque_control_requires_negotiation_and_only_signals_edges() {
    let mut wire = Vec::new();
    let mut sent = false;
    let on = Settings::default();
    let off = Settings {
        flags: on.flags & !VULKAN,
        ..on
    };
    sync_opaque(&mut wire, false, on, &mut sent).unwrap();
    assert!(wire.is_empty());
    assert!(sync_opaque(&mut &mut [0u8; 3][..], true, on, &mut sent).is_err());
    assert!(!sent);
    for next in [on, on, off] {
        sync_opaque(&mut wire, true, next, &mut sent).unwrap();
    }
    assert_eq!(wire.as_slice(), b"XLB1\0\0\0\x01XLB1\0\0\0\0");
}

#[test]
fn streaming_defaults_enable_supported_paths_and_allow_manual_fallback() {
    let mut s = Settings::default();
    assert!(s.validate().is_ok());
    assert_eq!(s.flags, 27);
    assert_eq!(s.gaze_steps, 1);
    assert_eq!(s.driver_word(), 259);
    s.flags = 0;
    s.gaze_steps = 0;
    assert!(s.validate().is_ok());
    assert_eq!(s.driver_word(), 0);
    for flags in [4, 32, 48, 256, u32::MAX] {
        s.flags = flags;
        assert!(s.validate().is_err());
    }
    s.flags = BUFFER | SCHEDULING | VULKAN | STEREO;
    s.gaze_steps = 2;
    assert!(s.validate().is_ok());
    assert_eq!(s.driver_word(), 515);
    s.gaze_steps = 3;
    assert!(s.validate().is_err());
}
