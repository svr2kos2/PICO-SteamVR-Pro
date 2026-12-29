//! Column vectors in metres. No Standing/Chaperone transform enters a profile.
use serde::{Deserialize, Serialize};
use std::io::{self, Read};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct Rigid(pub [f64; 12]);

impl Rigid {
    pub fn valid(self) -> bool {
        let m = self.0;
        if !m.iter().all(|v| v.is_finite() && v.abs() <= 1000.) {
            return false;
        }
        for i in 0..3 {
            let a = i * 4;
            let b = (i + 1) % 3 * 4;
            let c = (i + 2) % 3 * 4;
            let norm: f64 = m[a..a + 3].iter().map(|v| v * v).sum();
            if (norm - 1.).abs() > 0.0001 {
                return false;
            }
            for j in 0..3 {
                let x = (j + 1) % 3;
                let y = (j + 2) % 3;
                if (m[a + x] * m[b + y] - m[a + y] * m[b + x] - m[c + j]).abs() > 0.0001 {
                    return false;
                }
            }
        }
        true
    }

    pub fn compose(self, rhs: Self) -> Self {
        Self(std::array::from_fn(|n| {
            let (r, c) = (n / 4 * 4, n % 4);
            let t = if c == 3 { self.0[r + 3] } else { 0. };
            (0..3).fold(t, |v, k| v + self.0[r + k] * rhs.0[k * 4 + c])
        }))
    }

    pub fn inverse(self) -> Self {
        Self(std::array::from_fn(|n| {
            let (r, c) = (n / 4, n % 4);
            if c < 3 {
                self.0[c * 4 + r]
            } else {
                -(0..3)
                    .map(|k| self.0[k * 4 + r] * self.0[k * 4 + 3])
                    .sum::<f64>()
            }
        }))
    }

    pub fn pose([tx, ty, tz, x, y, z, w]: [f64; 7]) -> Option<Self> {
        let norm = x * x + y * y + z * z + w * w;
        if (norm - 1.).abs() > 0.001 {
            return None;
        }
        let s = 2. / norm;
        let m = Self([
            1. - s * (y * y + z * z),
            s * (x * y - w * z),
            s * (x * z + w * y),
            tx,
            s * (x * y + w * z),
            1. - s * (x * x + z * z),
            s * (y * z - w * x),
            ty,
            s * (x * z - w * y),
            s * (y * z + w * x),
            1. - s * (x * x + y * y),
            tz,
        ]);
        m.valid().then_some(m)
    }

    pub fn distance(self, other: Self) -> (f64, f64) {
        let mut position = 0.;
        let mut rotation = 0.;
        for (i, (a, b)) in self.0.into_iter().zip(other.0).enumerate() {
            let d = (a - b).powi(2);
            if i % 4 == 3 {
                position += d;
            } else {
                rotation += d;
            }
        }
        (
            position.sqrt(),
            2. * (rotation / 8.).sqrt().min(1.).asin().to_degrees(),
        )
    }

    pub fn close(self, rhs: Self) -> bool {
        self.0
            .iter()
            .zip(rhs.0)
            .all(|(a, b)| (a - b).abs() < 0.0005)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Key {
    pub headset: [u8; 16],
    pub anchor: [u8; 16],
}

impl Key {
    pub fn target(self) -> String {
        let mut bytes = [0; 32];
        bytes[..16].copy_from_slice(&self.headset);
        bytes[16..].copy_from_slice(&self.anchor);
        format!(
            "{:032x}",
            u128::from_be_bytes(super::rooms::hash(&bytes)[..16].try_into().unwrap())
        )
    }
    pub fn short(self) -> String {
        let id = u128::from_be_bytes(self.anchor);
        format!("{:08x}…{:04x}", id >> 96, id as u16)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Report {
    pub(super) state: u32,
    pub(super) generation: u32,
    pub(super) headset: [u8; 16],
    pub(super) visible: Vec<(Key, Rigid)>,
    pub(super) request: u32,
    pub(super) result: u32,
    pub(super) created: [u8; 16],
    pub(crate) multi: bool,
}

fn pose(data: &[u8]) -> Option<Rigid> {
    Rigid::pose(std::array::from_fn(|n| {
        f32::from_be_bytes(data[4 * n..4 * n + 4].try_into().unwrap()) as f64
    }))
}
fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap())
}
impl Report {
    pub(super) fn lift(&mut self, dy: f64) {
        for (_, pose) in &mut self.visible {
            pose.0[7] += dy;
        }
    }
    pub(super) fn get(&self, key: Key) -> Option<Rigid> {
        self.visible
            .iter()
            .find_map(|(k, p)| (*k == key).then_some(*p))
    }
    pub fn ready(&self) -> bool {
        matches!(self.state, 1 | 2)
    }
    fn unavailable(mut self) -> Self {
        self.state = 4;
        self.visible.clear();
        self.result = 0;
        self.request = 0;
        self.created = [0; 16];
        self
    }
    // Original one-anchor clients remain read-only. They cannot assert that
    // other visible anchors agree, so they cannot drive automatic recovery.
    pub fn read(input: &mut impl Read) -> io::Result<Self> {
        let mut b = [0; 68];
        input.read_exact(&mut b)?;
        let headset = b[8..24].try_into().unwrap();
        let mut r = Self {
            state: word(&b, 0),
            generation: word(&b, 4),
            headset,
            visible: vec![],
            request: 0,
            result: 0,
            created: [0; 16],
            multi: false,
        };
        let key = Key {
            headset,
            anchor: b[24..40].try_into().unwrap(),
        };
        if headset == [0; 16] || r.generation == 0 || r.state > 4 {
            return Ok(r.unavailable());
        }
        if r.state == 1 {
            let Some(p) = pose(&b[40..]) else {
                return Ok(r.unavailable());
            };
            if key.anchor == [0; 16] {
                return Ok(r.unavailable());
            }
            r.visible.push((key, p));
        } else if b[24..].iter().any(|&v| v != 0) {
            return Ok(r.unavailable());
        }
        Ok(r)
    }
    pub fn read_all(input: &mut impl Read) -> io::Result<Self> {
        let mut b = [0; 52];
        input.read_exact(&mut b)?;
        let count = word(&b, 48);
        if count > 128 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "oversized anchor set",
            ));
        }
        let headset = b[8..24].try_into().unwrap();
        let mut r = Self {
            state: word(&b, 0),
            generation: word(&b, 4),
            headset,
            visible: Vec::with_capacity(count as usize),
            request: word(&b, 24),
            result: word(&b, 28),
            created: b[32..48].try_into().unwrap(),
            multi: true,
        };
        let mut valid = matches!(r.state, 0 | 1 | 2 | 4)
            && (r.state == 1) == (count > 0)
            && r.generation != 0
            && headset != [0; 16]
            && r.result <= 4
            && (r.request == 0) == (r.result == 0)
            && (r.created != [0; 16]) == (r.result == 2);
        // Always drain the complete packet. Never silently drop just the
        // malformed member: doing so could hide an anchor disagreement.
        for _ in 0..count {
            let mut record = [0; 44];
            input.read_exact(&mut record)?;
            let key = Key {
                headset,
                anchor: record[..16].try_into().unwrap(),
            };
            if let Some(p) = pose(&record[16..]) {
                valid &= key.anchor != [0; 16];
                r.visible.push((key, p));
            } else {
                valid = false;
            }
        }
        r.visible.sort_by_key(|p| p.0.anchor);
        if !valid || r.visible.windows(2).any(|p| p[0].0 == p[1].0) {
            return Ok(r.unavailable());
        }
        Ok(r)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_after_reference_change_uses_inverse_on_save() {
        let anchor = Rigid([0., 0., 1., 1., 0., 1., 0., 2., -1., 0., 0., 3.]);
        let calibration = Rigid([1., 0., 0., 5., 0., 0., -1., 4., 0., 1., 0., 2.]);
        let saved = anchor.inverse().compose(calibration);
        assert_eq!(anchor.compose(saved), calibration);
        let after = Rigid([1., 0., 0., -1., 0., 1., 0., 1., 0., 0., 1., 6.]);
        assert_eq!(
            after.compose(saved),
            Rigid([0., -1., 0., 0., 0., 0., -1., 3., 1., 0., 0., 10.])
        );
        assert!(saved.valid());
        for bad in [f64::NAN, -1., 0., 1.02] {
            let mut m = calibration;
            m.0[0] = bad;
            assert!(!m.valid());
        }
    }

    #[test]
    fn reject_malformed_anchor_without_using_stale_pose() {
        let mut b = [0u8; 68];
        b[3] = 1;
        b[7] = 23;
        b[8] = 12;
        b[24] = 19;
        b[40..44].copy_from_slice(&1.25f32.to_be_bytes());
        b[64..].copy_from_slice(&1f32.to_be_bytes());
        let r = Report::read(&mut &b[..]).unwrap();
        assert_eq!(r.visible[0].1.0[3], 1.25);
        assert_eq!(r.generation, 23);
        for i in [3, 7, 8, 24, 64] {
            let mut bad = b;
            bad[i] = 0;
            assert!(Report::read(&mut &bad[..]).unwrap().visible.is_empty());
        }
        b[40..44].copy_from_slice(&f32::NAN.to_be_bytes());
        assert!(Report::read(&mut &b[..]).unwrap().visible.is_empty());
        assert!(Report::read(&mut &b[..67]).is_err());
    }

    #[test]
    fn multi_snapshot_is_atomic_and_bounded() {
        let mut frame = [0u8; 52 + 88];
        frame[3] = 1;
        frame[7] = 1;
        frame[8] = 3;
        frame[27] = 7;
        frame[31] = 2;
        frame[32] = 6;
        frame[51] = 2;
        for (idx, uuid) in [(52, 6), (96, 4)] {
            frame[idx] = uuid;
            frame[idx + 40..idx + 44].copy_from_slice(&1f32.to_be_bytes());
        }
        let r = Report::read_all(&mut &frame[..]).unwrap();
        assert_eq!((r.request, r.result, r.created[0]), (7, 2, 6));
        assert_eq!(r.visible.len(), 2);
        assert_eq!(r.visible[0].0.anchor[0], 4);
        frame[96] = 6;
        assert_eq!(Report::read_all(&mut &frame[..]).unwrap().state, 4);
        frame[96] = 4;
        frame[112..116].copy_from_slice(&f32::NAN.to_be_bytes());
        assert_eq!(Report::read_all(&mut &frame[..]).unwrap().state, 4);
        frame[51] = 129;
        assert!(Report::read_all(&mut &frame[..]).is_err());
    }
}
