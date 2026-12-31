//! Optional snapshots for local readers, and a separate hand feed for the driver.
//! These mappings have no PVR1 frames, commands, ACKs or driver ownership data.

use psvrp_protocol::{Gaze, Hands, Pose};
use std::{
    ffi::c_void,
    io,
    ptr::{self, NonNull},
    sync::atomic::{AtomicU32, Ordering},
};

pub const NAME: &str = r"Local\PSVRP_Pro_Inputs_1";
pub const HANDS_NAME: &str = r"Local\PSVRP_Pro_InputHands_1";
const DRIVER_HANDS: &str = r"Local\PSVRP_Pro_Hands_1";
const MAGIC: u32 = u32::from_le_bytes(*b"PIN1");
const HANDS_MAGIC: u32 = u32::from_le_bytes(*b"PHN1");
const HEAD: u32 = 1;
const GAZE: u32 = 2;
const WORDS: usize = 32;
const HAND_WORDS: usize = 2 + 26 * 7;
const HANDS_WORDS: usize = WORDS + 2 + 2 * HAND_WORDS;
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
struct Mapping<const N: usize, const SIGNATURE: u32> {
    view: NonNull<[AtomicU32; N]>,
    _mapping: Handle,
    _lease: Handle,
}

// SAFETY: The handles and mapped view are process-wide. The named mutex is
// only a lifetime lease (never acquired). All writes require exclusive access,
// so ownership, including cleanup, can move to another thread.
unsafe impl<const N: usize, const SIGNATURE: u32> Send for Mapping<N, SIGNATURE> {}

impl<const N: usize, const SIGNATURE: u32> Mapping<N, SIGNATURE> {
    const BYTES: u32 = (N * 4) as u32;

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
                Self::BYTES,
                name.as_ptr(),
            ))?;
            let view = NonNull::new(MapViewOfFile(
                mapping.0.as_ptr(),
                FILE_MAP_WRITE,
                0,
                0,
                Self::BYTES as usize,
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

    fn write(&mut self, mut data: [u32; N]) {
        // SAFETY: the page-aligned view lives until Drop. Every shared word
        // is accessed atomically, including floats and both halves of a u64.
        let words = unsafe { self.view.as_ref() };
        data[1..4].copy_from_slice(&[SIGNATURE, 1, Self::BYTES]);
        // An interrupted writer can leave an odd sequence in a surviving view.
        let odd = words[0].load(Ordering::Relaxed) | 1;
        words[0].store(odd, Ordering::SeqCst);
        for (dst, src) in words[1..].iter().zip(&data[1..]) {
            dst.store(*src, Ordering::Release);
        }
        words[0].store(odd.wrapping_add(1), Ordering::Release);
    }

    fn clear(&mut self) {
        self.write([0; N]);
    }
}

impl<const N: usize, const SIGNATURE: u32> Drop for Mapping<N, SIGNATURE> {
    fn drop(&mut self) {
        self.clear();
        // SAFETY: release the view before dropping its mapping and writer lease.
        unsafe { UnmapViewOfFile(self.view.as_ptr().cast()) };
    }
}

fn head(pose: &Pose, gaze: &Gaze) -> [u32; WORDS] {
    let mut data = [0; WORDS];
    data[4] = std::process::id();
    data[5] = HEAD;
    // SAFETY: GetTickCount64 has no preconditions.
    let now = unsafe { GetTickCount64() };
    for (i, v) in [(6, now), (8, pose.id), (10, pose.sample_ns)] {
        data[i] = v as u32;
        data[i + 1] = (v >> 32) as u32;
    }
    data[12..20].copy_from_slice(&pose.values.map(f32::to_bits));
    if gaze.sample_ns != 0 {
        data[5] |= GAZE;
        data[20] = gaze.sample_ns as u32;
        data[21] = (gaze.sample_ns >> 32) as u32;
        data[22..26].copy_from_slice(&gaze.rotation.map(f32::to_bits));
        let [_, _, _, x, y, z, w, _] = pose.values;
        let local = direction([x, y, z, w], gaze.rotation);
        data[26..29].copy_from_slice(&local.map(f32::to_bits));
    }
    data
}

/// Private driver components. No module or routing data enters public PHN1.
pub const MAX_ROUTES: usize = 96;
const ROUTE_WORDS: usize = 8 + MAX_ROUTES * 24;
const ROUTE_MAGIC: u32 = u32::from_le_bytes(*b"PRT1");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Component {
    pub name: String,
    pub device: u32,
    pub kind: u32,
    pub flags: u32,
}
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Signal {
    pub active: bool,
    pub values: [f32; 7],
}

pub struct RouteWriter {
    output: Mapping<ROUTE_WORDS, ROUTE_MAGIC>,
    layout: Box<[u32; ROUTE_WORDS]>,
}
impl RouteWriter {
    pub fn driver(components: &[Component]) -> io::Result<Self> {
        let mut layout = Box::new([0; ROUTE_WORDS]);
        if components.len() > MAX_ROUTES {
            return Err(io::Error::other("too many input sources"));
        }
        layout[4] = components.len() as u32;
        for (slot, c) in layout[8..]
            .as_chunks_mut::<24>()
            .0
            .iter_mut()
            .zip(components)
        {
            if c.name.len() >= 48 || !c.name.is_ascii() {
                return Err(io::Error::other("invalid input source"));
            }
            for (i, b) in c.name.bytes().enumerate() {
                slot[i / 4] |= (b as u32) << ((i % 4) * 8);
            }
            slot[12..15].copy_from_slice(&[c.device, c.kind, c.flags]);
        }
        let mut result = Self {
            output: Mapping::named(r"Local\PSVRP_Pro_Routes_1")?,
            layout,
        };
        result.publish(0, &[], [0; 2]);
        Ok(result)
    }
    pub fn publish(&mut self, pose_id: u64, signals: &[Signal], pinches: [u8; 2]) {
        let mut data = *self.layout;
        // PRT1 word 5, independent index/middle bits for left and right.
        data[5] = u32::from_le_bytes([pinches[0], pinches[1], 0, 0]);
        data[6] = pose_id as u32;
        data[7] = (pose_id >> 32) as u32;
        for (slot, signal) in data[8..].as_chunks_mut::<24>().0.iter_mut().zip(signals) {
            if signal.active {
                slot[15] = 1;
                slot[16..23].copy_from_slice(&signal.values.map(f32::to_bits));
            }
        }
        self.output.write(data);
    }
}

pub struct HandWriter(Mapping<HANDS_WORDS, HANDS_MAGIC>);
impl HandWriter {
    pub fn driver() -> io::Result<Self> {
        Ok(Self(Mapping::named(DRIVER_HANDS)?))
    }

    pub fn publish(&mut self, sample: &Hands, pose: &Pose, gaze: &Gaze) {
        // Never publish a pinch with another frame's pointing ray.
        if sample.pose_id != pose.id || sample.sample_ns.abs_diff(pose.sample_ns) > 150_000_000 {
            self.clear();
            return;
        }
        let mut data = [0; HANDS_WORDS];
        data[..WORDS].copy_from_slice(&head(pose, gaze));

        data[WORDS] = sample.sample_ns as u32;
        data[WORDS + 1] = (sample.sample_ns >> 32) as u32;
        for (dst, hand) in data[WORDS + 2..]
            .as_chunks_mut::<HAND_WORDS>()
            .0
            .iter_mut()
            .zip(&sample.hands)
        {
            dst[0] = hand.valid;
            dst[1] = hand.strength.to_bits();
            for (word, v) in dst[2..].iter_mut().zip(hand.joints.iter().flatten()) {
                *word = v.to_bits();
            }
        }
        self.0.write(data);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// The public PIN1 and PHN1 writers always share one enable/disable lifetime.
pub struct Writer {
    inputs: Mapping<WORDS, MAGIC>,
    hands: HandWriter,
}

impl Writer {
    pub fn create() -> io::Result<Self> {
        Self::named(NAME, HANDS_NAME)
    }

    fn named(name: &str, hands_name: &str) -> io::Result<Self> {
        Ok(Self {
            inputs: Mapping::named(name)?,
            hands: HandWriter(Mapping::named(hands_name)?),
        })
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
        let pose = Pose {
            id: pose_id,
            sample_ns: pose_ns,
            values,
        };
        let gaze = Gaze {
            sample_ns: gaze_ns,
            rotation: gaze_rotation,
        };
        self.inputs.write(head(&pose, &gaze));
    }

    /// Publish a validated HND1 and the corresponding POS1/EYE1.
    pub fn publish_hands(&mut self, hands: &Hands, pose: &Pose, gaze: &Gaze) {
        self.hands.publish(hands, pose, gaze);
    }

    pub fn clear(&mut self) {
        self.inputs.clear();
        self.hands.clear();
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
    fn hands_mapping_couples_rays_to_joints_and_clears_on_loss() -> io::Result<()> {
        unsafe extern "system" {
            fn OpenFileMappingW(access: u32, inherit: i32, name: *const u16) -> *mut c_void;
        }
        const READ: u32 = 4;
        const SIZE: usize = 1608;
        assert_eq!(HANDS_WORDS * 4, SIZE);
        let name = format!(r"Local\PSVRP_Hands_Test_{}", std::process::id());
        let public = format!("{name}_Public");
        let mut owner = Writer::named(&name, &public)?;
        let mut driver = HandWriter(Mapping::named(&format!("{name}_Driver"))?);
        let wide: Vec<_> = public.encode_utf16().chain([0]).collect();
        // SAFETY: read-only view, retained through publisher shutdown.
        let reader = unsafe { Handle::new(OpenFileMappingW(READ, 0, wide.as_ptr()))? };
        let view = unsafe { MapViewOfFile(reader.0.as_ptr(), READ, 0, 0, SIZE) };
        assert!(!view.is_null());
        // SAFETY: bounded atomic reads, no accesses after UnmapViewOfFile.
        let read = |i: usize| {
            assert!(i < HANDS_WORDS);
            unsafe { (*view.cast::<AtomicU32>().add(i)).load(Ordering::Acquire) }
        };
        let pose = Pose {
            id: (1 << 32) + 13,
            sample_ns: (2 << 32) + 42,
            values: [0.5, 1.65, -1., 0., 0., 0., 1., 0.064],
        };
        let gaze = Gaze {
            sample_ns: pose.sample_ns,
            rotation: [0., 0., 0., 1.],
        };
        let mut hands = Hands {
            pose_id: pose.id,
            sample_ns: pose.sample_ns + 1,
            ..Hands::default()
        };
        hands.hands[1].valid = 1 << 25;
        hands.hands[1].strength = 0.75;
        hands.hands[1].joints[25] = [0.3, 1.2, -0.4, 0., 0., 0., 1.];
        hands.validate()?;
        driver.publish(&hands, &pose, &gaze);
        assert!((4..HANDS_WORDS).all(|i| read(i) == 0));
        owner.publish_hands(&hands, &pose, &gaze);
        assert!((29..32).all(|i| read(i) == 0));
        assert_eq!((read(1), read(2), read(3)), (HANDS_MAGIC, 1, SIZE as u32));
        assert_eq!((read(8), read(9), read(10), read(11)), (13, 1, 42, 2));
        assert_eq!((read(5), read(28)), (HEAD | GAZE, (-1f32).to_bits()));
        assert_eq!((read(32), read(33)), (43, 2));
        assert!((34..218).all(|i| read(i) == 0));
        assert_eq!((read(218), read(219)), (1 << 25, 0.75f32.to_bits()));
        assert_eq!((read(395), read(401)), (0.3f32.to_bits(), 1f32.to_bits()));
        let seq = read(0);
        owner.publish_hands(
            &Hands {
                hands: Default::default(),
                ..hands
            },
            &pose,
            &Gaze::MISSING,
        );
        assert_eq!(read(0), seq + 2);
        assert_eq!(read(5), HEAD);
        assert!((20..32).chain(34..HANDS_WORDS).all(|i| read(i) == 0));
        for invalid in [
            Hands {
                pose_id: pose.id + 1,
                ..hands
            },
            Hands {
                sample_ns: pose.sample_ns - 150_000_001,
                ..hands
            },
        ] {
            owner.publish_hands(&hands, &pose, &gaze);
            owner.publish_hands(&invalid, &pose, &gaze);
            assert!((4..HANDS_WORDS).all(|i| read(i) == 0));
        }
        owner.publish_hands(&hands, &pose, &gaze);
        owner.clear();
        assert!((4..HANDS_WORDS).all(|i| read(i) == 0));
        owner.publish_hands(&hands, &pose, &gaze);
        drop(owner);
        assert!((4..HANDS_WORDS).all(|i| read(i) == 0));
        // SAFETY: the separate driver view remains live after disabling sharing.
        let words = unsafe { driver.0.view.as_ref() };
        assert_eq!(words[218].load(Ordering::Acquire), 1 << 25);
        assert!((29..32).all(|i| words[i].load(Ordering::Acquire) == 0));
        // SAFETY: no subsequent reader access.
        unsafe { UnmapViewOfFile(view) };
        Ok(())
    }

    #[test]
    fn readonly_view_tracks_reset_and_restart() -> io::Result<()> {
        unsafe extern "system" {
            fn OpenFileMappingW(access: u32, inherit: i32, name: *const u16) -> *mut c_void;
        }
        const READ: u32 = 4;
        let name = format!(r"Local\PSVRP_Inputs_Test_{}", std::process::id());
        const BYTES: u32 = Mapping::<WORDS, MAGIC>::BYTES;
        let hands = format!("{name}_Hands");
        let mut owner = Writer::named(&name, &hands)?;
        assert_eq!(
            Writer::named(&name, &hands).err().unwrap().kind(),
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
        let mut next = Writer::named(&name, &hands)?;
        next.publish(1, 42, pose, 0, q);
        assert_eq!((read(8), read(10)), (1, 42));
        next.clear();
        assert!((4..WORDS).all(|i| read(i) == 0));
        // SAFETY: no subsequent reader access.
        unsafe { UnmapViewOfFile(view) };
        Ok(())
    }
}
