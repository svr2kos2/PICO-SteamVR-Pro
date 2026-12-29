//! VRChat accepts one OSC blob containing all 102 keys, even for partial data.
//! The blob length excludes its trailing OSC padding.
//! https://creators.vrchat.com/avatars/face-tracking/osc/
//! https://docs.vrchat.com/docs/osc-eye-tracking

fn message(address: &str, tags: &str, size: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity((address.len() + 1).next_multiple_of(4) + 4 + size);
    for field in [address, tags] {
        bytes.extend_from_slice(field.as_bytes());
        bytes.resize((bytes.len() + 1).next_multiple_of(4), 0);
    }
    bytes
}

pub(super) fn parameter(address: &str, boolean: bool) -> Vec<u8> {
    if boolean {
        message(address, ",F", 0)
    } else {
        message(address, ",f", 4)
    }
}

pub(super) fn face(keys: &[u8; 102]) -> Vec<u8> {
    let mut bytes = message("/tracking/face/v1", ",b", 108);
    bytes.extend_from_slice(&102u32.to_be_bytes());
    bytes.extend_from_slice(keys);
    bytes.extend_from_slice(&[0; 2]);
    bytes
}

/// One combined head-local direction. VRChat determines convergence.
pub(super) fn gaze(pitch: f32, yaw: f32) -> Vec<u8> {
    let mut bytes = message("/tracking/eye/CenterPitchYaw", ",ff", 8);
    bytes.extend_from_slice(&pitch.to_be_bytes());
    bytes.extend_from_slice(&yaw.to_be_bytes());
    bytes
}

/// Only for avatars without full tracking. Full tracking carries separate lids.
pub(super) fn blink(closed: f32) -> Vec<u8> {
    let mut bytes = message("/tracking/eye/EyesClosedAmount", ",f", 4);
    bytes.extend_from_slice(&closed.clamp(0., 1.).to_be_bytes());
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_blob_and_osc_alignment() {
        let sample = std::array::from_fn(|i| 255 - i as u8);
        let msg = face(&sample);
        assert_eq!(&msg[..28], b"/tracking/face/v1\0\0\0,b\0\0\0\0\0\x66");
        assert_eq!(&msg[28..130], &sample);
        assert_eq!(&msg[130..], &[0, 0]);
    }

    #[test]
    fn center_angles_then_single_lid_amount() {
        let msg = gaze(-15., 20.);
        assert_eq!(&msg[..36], b"/tracking/eye/CenterPitchYaw\0\0\0\0,ff\0");
        assert_eq!(&msg[36..], &[0xc1, 0x70, 0, 0, 0x41, 0xa0, 0, 0]);
        let msg = blink(0.5);
        assert_eq!(&msg[..36], b"/tracking/eye/EyesClosedAmount\0\0,f\0\0");
        assert_eq!(&msg[36..], &[0x3f, 0, 0, 0]);
    }
}
