//! Handle to the verified PicoStreamingMicrophone render pin.
use std::{ffi::c_void, io, ptr::NonNull};

unsafe extern "C" {
    fn PicoMicOpen(endpoint: *const u16, out: *mut *mut c_void) -> u32;
    fn PicoMicWrite(pin: *mut c_void, mono: *const u8, bytes: u32) -> u32;
    fn PicoMicClose(pin: *mut c_void);
}

fn check(status: u32) -> io::Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

pub(super) struct Pin(NonNull<c_void>);
impl Pin {
    pub fn open(endpoint: &str) -> io::Result<Self> {
        let endpoint: Vec<_> = endpoint.encode_utf16().chain([0]).collect();
        let mut out = std::ptr::null_mut();
        // SAFETY: pass an MMDevice ID terminated by NUL and an owned output.
        // The callee does not retain the ID. On failure it frees its handle.
        check(unsafe { PicoMicOpen(endpoint.as_ptr(), &mut out) })?;
        NonNull::new(out)
            .map(Self)
            .ok_or_else(|| io::Error::other("missing PICO pin"))
    }
    pub fn write(&mut self, pcm: &[u8; 960]) -> io::Result<()> {
        // SAFETY: the callee copies this whole block into its own packet slot.
        check(unsafe { PicoMicWrite(self.0.as_ptr(), pcm.as_ptr(), pcm.len() as u32) })
    }
}
impl Drop for Pin {
    fn drop(&mut self) {
        // SAFETY: the owned handle is closed once after the last write.
        unsafe { PicoMicClose(self.0.as_ptr()) };
    }
}
