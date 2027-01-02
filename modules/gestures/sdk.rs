//! PSVRP gesture ABI v2. Each module uses only the helpers it needs.
#![allow(dead_code)]

pub const LEFT: usize = 0;
pub const RIGHT: usize = 1;
pub const RESET: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Hand {
    pub valid: u32,
    pub strength: f32,
    /// OpenXR default joint order. Metres xyz, quaternion xyzw.
    pub joints: [[f32; 7]; 26],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Frame {
    pub pose_id: u64,
    pub sample_ns: u64,
    /// Head position xyz, orientation xyzw, IPD in metres.
    pub pose: [f32; 8],
    pub flags: u32,
    pub reserved: u32,
    pub hands: [Hand; 2],
    pub inputs: [Output; 12],
    /// Optional manifest settings in declaration order. Switches are 0/1.
    pub settings: [f32; 32],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Output {
    pub active: u32,
    pub values: [f32; 7],
}

const _: () = {
    assert!(core::mem::size_of::<Hand>() == 736);
    assert!(core::mem::offset_of!(Frame, hands) == 56);
    assert!(core::mem::offset_of!(Frame, inputs) == 1528);
    assert!(core::mem::offset_of!(Frame, settings) == 1912);
    assert!(core::mem::size_of::<Frame>() == 2040);
    assert!(core::mem::size_of::<Output>() == 32);
};

impl Output {
    pub const OFF: Self = Self {
        active: 0,
        values: [0.; 7],
    };
    fn on(values: [f32; 7]) -> Self {
        if values.iter().all(|v| v.is_finite()) {
            Self { active: 1, values }
        } else {
            Self::OFF
        }
    }
    pub fn button(pressed: bool) -> Self {
        if pressed {
            Self::trigger(1.)
        } else {
            Self::OFF
        }
    }
    pub fn trigger(value: f32) -> Self {
        Self::on([value.clamp(0., 1.), 0., 0., 0., 0., 0., 0.])
    }
    pub fn joystick(x: f32, y: f32) -> Self {
        Self::on([x.clamp(-1., 1.), y.clamp(-1., 1.), 0., 0., 0., 0., 0.])
    }
    pub fn trackpad(x: f32, y: f32, touch: bool) -> Self {
        if !touch {
            return Self::OFF;
        }
        Self::on([x.clamp(-1., 1.), y.clamp(-1., 1.), 1., 0., 0., 0., 0.])
    }
    pub fn pose(xyz_xyzw: [f32; 7]) -> Self {
        Self::on(xyz_xyzw)
    }
}

pub trait Gesture<const N: usize>: Sized {
    const INITIAL: Self;

    fn recognize(&mut self, frame: &Frame) -> [Output; N];

    fn process(&mut self, frame: &Frame) -> [Output; N] {
        if frame.flags & RESET != 0 {
            *self = Self::INITIAL;
        }
        self.recognize(frame)
    }
}

/// Export a stateful processor with fixed-size input and output buffers.
macro_rules! export {
    ($processor:ty, $count:expr, $manifest:literal) => {
        #[cfg(target_arch = "wasm32")]
        mod abi {
            use super::*;
            use crate::sdk::{Frame, Gesture, Output};
            use core::mem::MaybeUninit;

            static mut FRAME: MaybeUninit<Frame> = MaybeUninit::zeroed();
            static mut STATE: $processor = <$processor as Gesture<$count>>::INITIAL;
            static mut OUTPUT: [Output; $count] = [Output::OFF; $count];

            #[unsafe(no_mangle)]
            pub extern "C" fn psvrp_metadata() -> u32 {
                concat!($manifest, "\0").as_ptr() as u32
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn psvrp_frame() -> u32 {
                (&raw mut FRAME) as u32
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn psvrp_settings() -> u32 {
                psvrp_frame() + core::mem::offset_of!(Frame, settings) as u32
            }

            #[unsafe(no_mangle)]
            pub extern "C" fn psvrp_process() -> u32 {
                // SAFETY: the VM is single-threaded with no imports or reentry.
                // The frame is zero-initialized and all input bit patterns are valid.
                unsafe {
                    let frame = (&*(&raw const FRAME)).assume_init_ref();
                    OUTPUT = (&mut *(&raw mut STATE)).process(frame);
                }
                (&raw const OUTPUT) as u32
            }
        }
    };
}
pub(crate) use export;

#[cfg(target_arch = "wasm32")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    core::arch::wasm32::unreachable()
}

/// Stable no_std Rust has no scalar sqrt. For the normal finite, nonnegative
/// squared distances here, three Newton steps from half the exponent suffice.
pub fn sqrt(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut s = f32::from_bits((x.to_bits() >> 1) + 0x1fc0_0000);
    for _ in 0..3 {
        s = (s + x / s) * 0.5;
    }
    s
}

#[derive(Clone, Copy, Default)]
pub struct Vec3(pub f32, pub f32, pub f32);

impl core::ops::Sub for Vec3 {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        Self(self.0 - b.0, self.1 - b.1, self.2 - b.2)
    }
}

impl Vec3 {
    pub fn dot(self, b: Self) -> f32 {
        self.0 * b.0 + self.1 * b.1 + self.2 * b.2
    }
    pub fn cross(self, b: Self) -> Self {
        Self(
            self.1 * b.2 - self.2 * b.1,
            self.2 * b.0 - self.0 * b.2,
            self.0 * b.1 - self.1 * b.0,
        )
    }
    pub fn length(self) -> f32 {
        sqrt(self.dot(self))
    }
}

impl Hand {
    pub fn has(&self, mask: u32) -> bool {
        self.valid & mask == mask
    }
    /// The caller must check the validity bits of all required joints first.
    pub fn point(&self, joint: usize) -> Vec3 {
        let [x, y, z, ..] = self.joints[joint];
        Vec3(x, y, z)
    }
    pub fn distance(&self, a: usize, b: usize) -> f32 {
        (self.point(a) - self.point(b)).length()
    }
    /// Default pinch check for modules that reject conflicting gestures.
    pub fn index_pinched(&self) -> bool {
        self.index_pinched_at(0.022)
    }
    pub fn index_pinched_at(&self, limit: f32) -> bool {
        if !self.has((1 << 5) | (1 << 10)) {
            return false;
        }
        let d = self.distance(5, 10);
        (0.001..=limit).contains(&d) && (self.strength >= 0.8 || d <= 0.015)
    }
}

#[cfg(test)]
#[test]
fn metric_precision() {
    for i in 0..=2000 {
        let x = i as f32 * 0.0005;
        assert!((sqrt(x * x) - x).abs() <= 2.0e-7 * x);
    }
}
