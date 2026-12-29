//! XFL1 carries an absolute vertical correction relative to the XR world
//! chosen for the first POS1. Never accumulate deltas on the tracking path.
use super::*;

#[derive(Debug, Copy, Clone)]
pub(super) struct Floor {
    pub generation: u32,
    pub source: u32,
    pub y: f32,
}

impl Default for Floor {
    fn default() -> Self {
        Self {
            generation: 1,
            source: 0,
            y: 0.0,
        }
    }
}

impl Floor {
    pub fn read(input: &mut impl Read) -> io::Result<Self> {
        let mut payload = [[0; 4]; 3];
        input.read_exact(payload.as_flattened_mut())?;
        let [generation, source, bits] = payload;
        let generation = u32::from_be_bytes(generation);
        let source = u32::from_be_bytes(source);
        let y = f32::from_be_bytes(bits);
        if !(1..=i32::MAX as u32).contains(&generation)
            || source > 2
            || !(-100.0..=100.0).contains(&y)
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self {
            generation,
            source,
            y,
        })
    }

    pub fn hands(self, hands: &mut Hands) {
        if self.y != 0.0 {
            for hand in &mut hands.hands {
                for (i, joint) in hand.joints.iter_mut().enumerate() {
                    if hand.valid & (1 << i) != 0 {
                        joint[1] += self.y;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_packet_and_hand_mask() {
        let mut packet = b"XFL1\0\0\0\x02\0\0\0\x01\x3e\0\0\0RDY1\0\0\0\x03".as_slice();
        let HeadsetPacket::Floor(sample) = HeadsetPacket::read(&mut packet).unwrap() else {
            panic!()
        };
        assert_eq!((sample.generation, sample.source, sample.y), (2, 1, 0.125));
        assert!(matches!(
            HeadsetPacket::read(&mut packet),
            Ok(HeadsetPacket::Ready(3))
        ));
        for bad in [
            [0u32, 1, 0],
            [1, 3, 0],
            [2, 0, f32::NAN.to_bits()],
            [1, 1, 101f32.to_bits()],
        ] {
            let bytes = bad.map(u32::to_be_bytes).concat();
            assert!(Floor::read(&mut bytes.as_slice()).is_err());
        }
        assert!(Floor::read(&mut [0u8; 11].as_slice()).is_err());
        let mut hands = Hands {
            pose_id: 1,
            sample_ns: 7,
            ..Default::default()
        };
        for h in &mut hands.hands {
            h.valid = 1 << 4;
            h.joints[4] = [0.3, 1.5, 0.4, 0., 0., 0., 1.];
        }
        sample.hands(&mut hands);
        hands.validate().unwrap();
        for h in &hands.hands {
            assert_eq!(h.joints[4], [0.3, 1.625, 0.4, 0., 0., 0., 1.]);
            assert_eq!(h.joints[5], [0.; 7]);
        }
    }
}
