use crate::{
    Config, Error, Frame,
    slot::{MAPPING_SIZE, Reader, Shared},
};
use std::{
    ffi::c_void,
    io,
    ptr::{self, NonNull},
};

const PAGE_READWRITE: u32 = 4;
const FILE_MAP_WRITE: u32 = 2;
const ERROR_ALREADY_EXISTS: u32 = 183;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileMappingW(
        file: *mut c_void,
        attrs: *const c_void,
        protect: u32,
        size_high: u32,
        size_low: u32,
        name: *const u16,
    ) -> *mut c_void;
    fn GetLastError() -> u32;
    fn CreateEventW(
        attrs: *const c_void,
        manual: i32,
        initial: i32,
        name: *const u16,
    ) -> *mut c_void;
    fn WaitForSingleObject(object: *mut c_void, timeout: u32) -> u32;
    fn MapViewOfFile(
        handle: *mut c_void,
        access: u32,
        high: u32,
        low: u32,
        size: usize,
    ) -> *mut c_void;
    fn UnmapViewOfFile(ptr: *const c_void) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn GetTickCount64() -> u64;
    fn QueryPerformanceCounter(counter: *mut i64) -> i32;
}

fn tick() -> u64 {
    // SAFETY: GetTickCount64 has no preconditions.
    unsafe { GetTickCount64() }
}

struct Mapping {
    handle: NonNull<c_void>,
    view: NonNull<c_void>,
}

impl Mapping {
    fn create(name: &str) -> io::Result<Self> {
        if !matches!(name.strip_prefix(r"Local\"), Some(id) if !id.is_empty() && !id.contains(['\\', '\0']))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a Local\\ mapping name",
            ));
        }
        let name: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
        // SAFETY: paging file handle, default access descriptor, NUL-terminated
        // name, and a length fitting in the low DWORD. Never attach to an
        // existing mapping, even if only the previous producer still has it.
        unsafe {
            let raw = CreateFileMappingW(
                -1isize as *mut c_void,
                ptr::null(),
                PAGE_READWRITE,
                0,
                MAPPING_SIZE as u32,
                name.as_ptr(),
            );
            let status = GetLastError();
            let handle =
                NonNull::new(raw).ok_or_else(|| io::Error::from_raw_os_error(status as i32))?;
            if status == ERROR_ALREADY_EXISTS {
                CloseHandle(raw);
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "PVR1 mapping is in use",
                ));
            }
            let view = MapViewOfFile(raw, FILE_MAP_WRITE, 0, 0, MAPPING_SIZE);
            let Some(view) = NonNull::new(view) else {
                let err = io::Error::last_os_error();
                CloseHandle(raw);
                return Err(err);
            };
            Ok(Self { handle, view })
        }
    }

    fn shared(&self) -> Shared<'_> {
        // SAFETY: page aligned, zero-filled mapping, alive until Drop. Both
        // endpoints follow the single-producer slot protocol in native/README.md.
        unsafe { Shared::from_ptr(self.view.as_ptr().cast()) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: exactly one owner for both handles. No outstanding slices.
        unsafe {
            UnmapViewOfFile(self.view.as_ptr());
            CloseHandle(self.handle.as_ptr());
        }
    }
}

struct FrameEvent(NonNull<c_void>);
impl FrameEvent {
    fn create(shared: Shared<'_>) -> Option<Self> {
        let pid = std::process::id();
        let mut counter = 0;
        // SAFETY: valid writable pointer. The suffix is an identity, not a secret.
        if unsafe { QueryPerformanceCounter(&mut counter) } == 0 {
            return None;
        }
        let name: Vec<_> = format!(r"Local\PSVRP_Pro_Frame_{pid:08X}_{counter:016X}")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        // SAFETY: default security descriptor, auto-reset, initially nonsignalled,
        // and a NUL-terminated event name. Never attach to an old event.
        let (handle, error) = unsafe {
            let raw = CreateEventW(ptr::null(), 0, 0, name.as_ptr());
            (raw, GetLastError())
        };
        let event = Self(NonNull::new(handle)?);
        if error == ERROR_ALREADY_EXISTS {
            return None;
        }
        shared.advertise_event(pid, counter as u64);
        Some(event)
    }
}
impl Drop for FrameEvent {
    fn drop(&mut self) {
        // SAFETY: exclusive owner. The driver owns a separate handle.
        unsafe {
            CloseHandle(self.0.as_ptr());
        }
    }
}

/// Exclusive consumer of one named channel. Create on the stream worker thread.
pub struct Host {
    mapping: Mapping,
    reader: Reader,
    event: Option<FrameEvent>,
}

impl Host {
    pub fn create(name: &str, config: Config) -> io::Result<Self> {
        let mapping = Mapping::create(name)?;
        let event = FrameEvent::create(mapping.shared());
        let reader = Reader::new(mapping.shared(), config, tick())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        Ok(Self {
            mapping,
            reader,
            event,
        })
    }

    /// Set signed L/R/U/D tangents, translation and xyzw for each eye.
    /// Publish the unmodified headset parameters once before launching the
    /// native producer. The render projection is selected independently.
    pub fn set_optics(&mut self, eyes: [[f32; 11]; 2]) -> Result<(), Error> {
        self.mapping.shared().set_optics(eyes)
    }

    /// Producer receipt. Compare both the PID and eyes against the request.
    pub fn applied_optics(&self) -> Option<(u32, [[f32; 11]; 2])> {
        self.mapping.shared().applied_optics()
    }

    /// Current native fusion diagnostics in left, right order. A legacy
    /// driver leaves the zero-initialized word untouched.
    pub fn fusion_sources(&self) -> [u8; 2] {
        self.mapping.shared().fusion_sources()
    }

    pub fn controller_buttons(&self) -> [Option<u16>; 2] {
        self.mapping.shared().controller_buttons()
    }

    /// Authorized XHI keys and signed crown motion, independent of hand tracking.
    pub fn publish_lab(&mut self, control: u32) {
        self.mapping.shared().lab_control(control);
    }

    pub fn publish_headset_input(&mut self, held: u8, turn: i8) {
        self.mapping.shared().headset_input(held, turn);
    }

    /// Keep the coverage band opt-in, including when reusing a live encoder.
    pub fn set_overlay(&self, enabled: bool) {
        self.mapping.shared().set_overlay(enabled);
    }

    pub fn steamvr_scale(&self) -> Option<f32> {
        self.mapping.shared().steamvr_scale()
    }

    /// Driver request, retained across socket resets. Does not alter XRF1.
    pub fn set_projection_correction(&self, calibrated: bool) {
        self.mapping.shared().set_projection_correction(calibrated);
    }

    /// Driver receipt: 0 pending/legacy, 1 native, 2 calibrated, 3 unavailable.
    pub fn projection_mode(&self) -> u32 {
        self.mapping.shared().projection_mode()
    }

    /// Set only before driver launch. 0 = automatic, 1 = NVENC, 2 = AMF.
    pub fn set_encoder(&mut self, backend: u32) {
        self.mapping.shared().set_encoder(backend);
    }

    /// A zero receipt is pending or a legacy driver. Errors are HRESULTs.
    pub fn encoder_status(&self) -> Result<u32, u32> {
        self.mapping.shared().encoder_status()
    }

    /// Publish xyz, xyzw and IPD. Uses the same PC time base as the driver.
    pub fn publish_pose(&mut self, id: u64, values: [f32; 8]) -> Result<(), Error> {
        let mut arrival = 0;
        // SAFETY: the counter points to a live i64.
        unsafe {
            QueryPerformanceCounter(&mut arrival);
        }
        self.mapping
            .shared()
            .publish_pose(id, values, tick(), arrival as u64)
    }

    /// Zero sample time explicitly requests a centered high-resolution region.
    pub fn publish_gaze(&mut self, ns: u64, rotation: [f32; 4]) {
        self.mapping
            .shared()
            .write_gaze(ns, rotation, tick() as u32);
    }

    /// Poll once. Busy, stale and pre-IDR frames yield None, without waiting.
    pub fn try_frame(&mut self) -> Result<Option<Frame>, Error> {
        self.reader.poll(self.mapping.shared(), tick)
    }

    /// Both peers have a handle. The event is a hint, never proof of a frame.
    pub fn frame_event_ready(&self) -> bool {
        self.event.is_some() && self.mapping.shared().frame_event_ready()
    }

    /// Called only after an empty poll. Preserve the 1 ms timeout so pose,
    /// controls and watchdogs keep moving even when there is no video.
    pub fn wait_frame_hint(&mut self) -> bool {
        if let Some(event) = &self.event
            && self.mapping.shared().frame_event_ready()
        {
            // SAFETY: valid live handle under exclusive borrow of the host.
            match unsafe { WaitForSingleObject(event.0.as_ptr(), 1) } {
                0 => return true,
                258 => return false, // WAIT_TIMEOUT
                _ => self.event = None,
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
        false
    }

    /// Submit one VID4 change. Continue draining the old stream while pending.
    pub fn request_video(
        &mut self,
        render: u16,
        mbps: u16,
        preset: u16,
        codec: psvrp_protocol::Codec,
    ) -> Result<(), Error> {
        self.reader
            .request_video(self.mapping.shared(), render, mbps, preset, codec)
    }

    /// On success the next picture is checked against the new profile.
    pub fn video_reply(&mut self) -> Option<Result<(), u32>> {
        self.reader.video_reply(self.mapping.shared())
    }

    /// Drop pictures from decoder setup, retaining live pose and eye history.
    pub fn resume_video(&mut self) {
        self.reader.resume_video(self.mapping.shared(), tick());
    }

    /// Invalidate pose and queued frames on session change. Resume at an IDR.
    pub fn reset(&mut self) {
        self.reader.reset(self.mapping.shared(), tick());
    }

    /// This only asks the producer to recover. Continue checking the actual NALs.
    pub fn request_idr(&self) {
        self.mapping.shared().request_idr();
    }

    /// Ask only the vrserver that acknowledged this session to shut down.
    pub fn request_shutdown(&self, pid: u32) -> bool {
        self.mapping.shared().request_shutdown(pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_event_cannot_wake_new_mapping() {
        let name = format!(r"Local\PSVRP_Pro_Event_Test_{}", std::process::id());
        let old = Host::create(&name, Config::default())
            .unwrap()
            .event
            .unwrap();
        let current = Host::create(&name, Config::default()).unwrap();
        let new = current.event.as_ref().unwrap();
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn SetEvent(object: *mut c_void) -> i32;
        }
        // SAFETY: both handles remain open throughout these nonblocking waits.
        unsafe {
            assert_ne!(SetEvent(old.0.as_ptr()), 0);
            assert_eq!(WaitForSingleObject(new.0.as_ptr(), 0), 258);
            assert_eq!(WaitForSingleObject(old.0.as_ptr(), 0), 0);
        }
    }

    #[test]
    fn exclusive_and_reusable_after_drop() {
        let name = format!(r"Local\PSVRP_Pro_Test_{}", std::process::id());
        let mut host = Host::create(&name, Config::default()).unwrap();
        assert_eq!(
            Host::create(&name, Config::default()).err().unwrap().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(host.try_frame().unwrap().is_none());
        drop(host);
        assert!(Host::create(&name, Config::default()).is_ok());
        for invalid in ["", "Global\\x", "Local\\", "Local\\x\0dup", "Local\\x\\y"] {
            assert!(Host::create(invalid, Config::default()).is_err());
        }
    }
}
