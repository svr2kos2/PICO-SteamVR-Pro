//! HND1 carries an independent left/right hand sample for the preceding POS1.
//! Driver-local transforms and gesture decisions never travel on this wire.
use super::{bytes, ensure, floats, norm2, packet};
use std::io::{self, Read, Write};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hand {
    /// Bit i means that joint i has a valid position AND orientation.
    pub valid: u32,
    /// Thumb/index pinch, 0 open to 1 pinched.
    pub strength: f32,
    /// OpenXR joint order. Metres xyz and quaternion xyzw in POS1 space.
    pub joints: [[f32; 7]; 26],
}

impl Hand {
    const BYTES: usize = 8 + 26 * 28;

    fn validate(&self) -> io::Result<()> {
        ensure(
            self.valid >> 26 == 0
                && (0.0..=1.0).contains(&self.strength)
                && (self.valid != 0 || self.strength == 0.0),
            "invalid hand mask or strength",
        )?;
        for (index, joint) in self.joints.iter().enumerate() {
            if self.valid & (1 << index) == 0 {
                ensure(*joint == [0.0; 7], "uncleared missing joint")?;
            } else {
                ensure(
                    joint[..3].iter().all(|v| v.abs() < 100.0)
                        && (0.99..=1.01).contains(&norm2(&joint[3..])),
                    "invalid hand joint",
                )?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hands {
    pub pose_id: u64,
    pub sample_ns: u64,
    /// Left, then right. A missing hand is all zeroes, never a held pose.
    pub hands: [Hand; 2],
}

impl Hands {
    pub const BYTES: usize = 20 + 2 * Hand::BYTES;

    pub fn validate(&self) -> io::Result<()> {
        ensure(
            (1..=i64::MAX as u64).contains(&self.pose_id)
                && (1..=i64::MAX as u64).contains(&self.sample_ns),
            "invalid hand id or sample time",
        )?;
        for hand in &self.hands {
            hand.validate()?;
        }
        Ok(())
    }

    pub fn read(input: &mut impl Read) -> io::Result<Self> {
        let b = packet::<{ Self::BYTES }>(input, b"HND1")?;
        let sample = Self {
            pose_id: u64::from_be_bytes(bytes(&b, 4)),
            sample_ns: u64::from_be_bytes(bytes(&b, 12)),
            hands: std::array::from_fn(|i| {
                let offset = 20 + i * Hand::BYTES;
                Hand {
                    valid: u32::from_be_bytes(bytes(&b, offset)),
                    strength: f32::from_be_bytes(bytes(&b, offset + 4)),
                    joints: std::array::from_fn(|j| floats(&b, offset + 8 + j * 28)),
                }
            }),
        };
        sample.validate()?;
        Ok(sample)
    }

    pub fn write(&self, out: &mut impl Write) -> io::Result<()> {
        self.validate()?;
        let mut b = [0; Self::BYTES];
        b[..4].copy_from_slice(b"HND1");
        b[4..12].copy_from_slice(&self.pose_id.to_be_bytes());
        b[12..20].copy_from_slice(&self.sample_ns.to_be_bytes());
        for (dst, hand) in b[20..]
            .as_chunks_mut::<{ Hand::BYTES }>()
            .0
            .iter_mut()
            .zip(&self.hands)
        {
            dst[..4].copy_from_slice(&hand.valid.to_be_bytes());
            dst[4..8].copy_from_slice(&hand.strength.to_be_bytes());
            for (slot, v) in dst[8..]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(hand.joints.iter().flatten())
            {
                slot.copy_from_slice(&v.to_be_bytes());
            }
        }
        out.write_all(&b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Hands {
        let mut s = Hands {
            pose_id: 0x1122_3344_5566_7788,
            sample_ns: 1 << 40,
            ..Hands::default()
        };
        s.hands[0].valid = 1;
        s.hands[0].joints[0] = [-0.2, 1.0, -0.4, 0.0, 0.0, 0.0, 1.0];
        s.hands[1].valid = 1 << 25;
        s.hands[1].strength = 0.75;
        s.hands[1].joints[25] = [0.25, 1.5, -0.45, 0.6, 0.0, 0.0, 0.8];
        s
    }

    #[test]
    fn big_endian_fixed_size_and_independent_validity() {
        let mut s = sample();
        let mut buf = vec![];
        s.write(&mut buf).unwrap();
        assert_eq!(buf.len(), 1492);
        assert_eq!(&buf[..4], b"HND1");
        assert_eq!(&buf[4..12], &s.pose_id.to_be_bytes());
        assert_eq!(&buf[20..24], &1u32.to_be_bytes());
        assert_eq!(&buf[28..32], &(-0.2f32).to_be_bytes());
        assert_eq!(&buf[756..760], &(1u32 << 25).to_be_bytes());
        assert_eq!(&buf[760..764], &0.75f32.to_be_bytes());
        assert_eq!(&buf[1488..], &0.8f32.to_be_bytes());
        let first = s;
        s.hands = [Hand::default(); 2];
        s.write(&mut buf).unwrap();
        let mut cursor = buf.as_slice();
        assert_eq!(Hands::read(&mut cursor).unwrap(), first);
        assert_eq!(Hands::read(&mut cursor).unwrap(), s);
        assert!(cursor.is_empty());
    }

    #[test]
    fn rejects_invalid_joints_headers_and_truncation() {
        let mut buf = vec![];
        sample().write(&mut buf).unwrap();
        assert!(Hands::read(&mut &buf[..1491]).is_err());
        for (offset, bits) in [
            (0, 0),
            (12, 0),
            (20, 1 << 26),
            (24, f32::NAN.to_bits()),
            (28, f32::INFINITY.to_bits()),
            (28, 100.0f32.to_bits()),
            (52, 0),
            (56, 1f32.to_bits()),
            (760, 1.5f32.to_bits()),
            (1488, f32::NAN.to_bits()),
        ] {
            let mut bad = buf.clone();
            bad[offset..offset + 4].copy_from_slice(&bits.to_be_bytes());
            assert!(Hands::read(&mut bad.as_slice()).is_err(), "byte {offset}");
        }
        let mut bad = sample();
        bad.pose_id = 0;
        assert!(bad.write(&mut vec![]).is_err());
    }
}
