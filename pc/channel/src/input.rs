//! Optional input snapshot for local readers. See docs/inputs.md for the ABI.
//! This mapping has no PVR1 frames, commands, ACKs or driver ownership data.

use std::{
    ffi::c_void,
    io,
    ptr::{self, NonNull},
    sync::atomic::{AtomicU32, Ordering},
};

pub const NAME: &str = r"Local\PSVRP_Pro_Inputs_1";
const MAGIC: u32 = u32::from_le_bytes(*b"PIN1");
const HEAD: u32 = 1;
const GAZE: u32 = 2;
const WORDS: usize = 32;
const BYTES: u32 = (WORDS * 4) as u32;
const ERROR_ALREADY_EXISTS: u32 = 183;
const PAGE_READWRITE: u32 = 4;
const FILE_MAP_WRITE: u32 = 2;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(attrs: *const c_void, owner: i32, name: *const u16) -> *mut c_void;
    fn CreateFileMappingW(
        file: *mut c_void,
        attrs: *const c_void,
        protect: u32,
        high: u32,
        low: u32,
        name: *const u16,
    ) -> *mut c_void;
    fn GetLastError() -> u32;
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
}

struct Handle(NonNull<c_void>);
impl Handle {
    fn new(raw: *mut c_void) -> io::Result<Self> {
        NonNull::new(raw)
            .map(Self)
            .ok_or_else(io::Error::last_os_error)
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is owned and closed exactly once.
        unsafe { CloseHandle(self.0.as_ptr()) };
    }
}

/// Single writer. Clients can keep a read-only view through a producer restart.
pub struct Writer {
    view: NonNull<[AtomicU32; WORDS]>,
    _mapping: Handle,
    _lease: Handle,
}

// SAFETY: The handles and mapped view are process-wide. The named mutex is
// only a lifetime lease (never acquired). All writes require exclusive access,
// so ownership, including cleanup, can move to another thread.
unsafe impl Send for Writer {}

impl Writer {
    pub fn create() -> io::Result<Self> {
        Self::named(NAME)
    }

    fn named(name: &str) -> io::Result<Self> {
        let lease_name: Vec<_> = format!("{name}_Writer").encode_utf16().chain([0]).collect();
        let name: Vec<_> = name.encode_utf16().chain([0]).collect();
        // SAFETY: NUL-terminated names, default per-user security descriptor,
        // non-inheritable handles and a fixed-size pagefile mapping.
        unsafe {
            // Use the mutex's lifetime as an exclusive publisher lease. Never
            // wait for a lock or require readers to close their views first.
            let raw = CreateMutexW(ptr::null(), 0, lease_name.as_ptr());
            let status = GetLastError();
            let lease = Handle::new(raw)?;
            if status == ERROR_ALREADY_EXISTS {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "input publisher already running",
                ));
            }
            let mapping = Handle::new(CreateFileMappingW(
                -1isize as *mut c_void,
                ptr::null(),
                PAGE_READWRITE,
                0,
                BYTES,
                name.as_ptr(),
            ))?;
            let view = NonNull::new(MapViewOfFile(
                mapping.0.as_ptr(),
                FILE_MAP_WRITE,
                0,
                0,
                BYTES as usize,
            ))
            .ok_or_else(io::Error::last_os_error)?;
            let mut writer = Self {
                view: view.cast(),
                _mapping: mapping,
                _lease: lease,
            };
            writer.clear();
            Ok(writer)
        }
    }

    fn write(&mut self, mut data: [u32; WORDS]) {
        // SAFETY: the page-aligned view lives until Drop. Every shared word
        // is accessed atomically, including floats and both halves of a u64.
        let words = unsafe { self.view.as_ref() };
        data[1..4].copy_from_slice(&[MAGIC, 1, BYTES]);
        // An interrupted writer can leave an odd sequence in a surviving view.
        let odd = words[0].load(Ordering::Relaxed) | 1;
        words[0].store(odd, Ordering::SeqCst);
        for (dst, src) in words[1..].iter().zip(&data[1..]) {
            dst.store(*src, Ordering::Release);
        }
        words[0].store(odd.wrapping_add(1), Ordering::Release);
    }

    /// The caller supplies a validated POS1 and the corresponding EYE1.
    /// A zero eye timestamp invalidates the gaze without retaining old data.
    pub fn publish(
        &mut self,
        pose_id: u64,
        pose_ns: u64,
        values: [f32; 8],
        gaze_ns: u64,
        gaze_rotation: [f32; 4],
    ) {
        let mut data = [0; WORDS];
        data[4] = std::process::id();
        data[5] = HEAD;
        // SAFETY: GetTickCount64 has no preconditions.
        let now = unsafe { GetTickCount64() };
        for (i, v) in [(6, now), (8, pose_id), (10, pose_ns)] {
            data[i] = v as u32;
            data[i + 1] = (v >> 32) as u32;
        }
        data[12..20].copy_from_slice(&values.map(f32::to_bits));
        if gaze_ns != 0 {
            data[5] |= GAZE;
            data[20] = gaze_ns as u32;
            data[21] = (gaze_ns >> 32) as u32;
            data[22..26].copy_from_slice(&gaze_rotation.map(f32::to_bits));
            let [_, _, _, x, y, z, w, _] = values;
            let local = direction([x, y, z, w], gaze_rotation);
            data[26..29].copy_from_slice(&local.map(f32::to_bits));
        }
        self.write(data);
    }

    pub fn clear(&mut self) {
        self.write([0; WORDS]);
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.clear();
        // SAFETY: release the view before dropping its mapping and writer lease.
        unsafe { UnmapViewOfFile(self.view.as_ptr().cast()) };
    }
}

// Transform world-space gaze to head space, rotate forward (-Z). The wire
// accepts nearly unit quaternions, so divide by norm squared explicitly.
fn direction([a, b, c, d]: [f32; 4], [i, j, k, l]: [f32; 4]) -> [f32; 3] {
    let x = d * i - a * l - b * k + c * j;
    let y = d * j + a * k - b * l - c * i;
    let z = d * k - a * j + b * i - c * l;
    let w = d * l + a * i + b * j + c * k;
    let s = 2. / (x * x + y * y + z * z + w * w);
    [
        -s * (x * z + w * y),
        s * (w * x - y * z),
        s * (x * x + y * y) - 1.,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_relative_direction() {
        let identity = [0., 0., 0., 1.];
        let yaw = [0., 0.6, 0., 0.8];
        assert_eq!(direction(yaw, yaw), [0., 0., -1.]);
        let ray = direction(identity, yaw);
        assert!((ray[0] + 0.96).abs() < 1e-6 && (ray[2] + 0.28).abs() < 1e-6);
        assert!((direction(yaw, identity)[0] - 0.96).abs() < 1e-6);
    }

    #[test]
    fn readonly_view_tracks_reset_and_restart() -> io::Result<()> {
        unsafe extern "system" {
            fn OpenFileMappingW(access: u32, inherit: i32, name: *const u16) -> *mut c_void;
        }
        const READ: u32 = 4;
        let name = format!(r"Local\PSVRP_Inputs_Test_{}", std::process::id());
        let mut owner = Writer::named(&name)?;
        assert_eq!(
            Writer::named(&name).err().unwrap().kind(),
            io::ErrorKind::AlreadyExists
        );
        let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
        // SAFETY: use the same read-only access and bounds as a client.
        let reader = unsafe { Handle::new(OpenFileMappingW(READ, 0, wide.as_ptr()))? };
        let view = unsafe { MapViewOfFile(reader.0.as_ptr(), READ, 0, 0, BYTES as usize) };
        assert!(!view.is_null());
        // SAFETY: the mapped view is held across both writer lifetimes, and
        // this single-threaded test reads only between completed writes.
        let read = |i: usize| unsafe { (*view.cast::<AtomicU32>().add(i)).load(Ordering::Acquire) };
        let pose = [0.5, 1.65, -1., 0., 0., 0., 1., 0.064];
        let q = [0., 0., 0., 1.];
        owner.publish(13, 1 << 33, pose, 1 << 32, q);
        assert_eq!((read(1), read(2), read(3)), (MAGIC, 1, BYTES));
        assert_eq!((read(4), read(5)), (std::process::id(), HEAD | GAZE));
        assert_eq!((read(8), read(11), read(19)), (13, 2, pose[7].to_bits()));
        assert_eq!(
            (read(21), read(25), read(28)),
            (1, 1f32.to_bits(), (-1f32).to_bits())
        );
        let seq = read(0);
        assert_eq!(seq & 1, 0);
        owner.publish(14, 1 << 34, pose, 0, q);
        assert_eq!(read(5), HEAD);
        assert!((20..WORDS).all(|i| read(i) == 0));
        assert_eq!(read(0), seq + 2);
        std::thread::spawn(move || drop(owner)).join().unwrap();
        assert!((4..WORDS).all(|i| read(i) == 0));
        let mut next = Writer::named(&name)?;
        next.publish(1, 42, pose, 0, q);
        assert_eq!((read(8), read(10)), (1, 42));
        next.clear();
        assert!((4..WORDS).all(|i| read(i) == 0));
        // SAFETY: no subsequent reader access.
        unsafe { UnmapViewOfFile(view) };
        Ok(())
    }
}
