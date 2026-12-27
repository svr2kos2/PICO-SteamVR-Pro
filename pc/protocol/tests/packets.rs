use psvrp_protocol::{AUX_BYTES, Frame, Hello, MAX_AUX, MAX_HEVC, Optics, Pose};
use std::io::{self, Read};
fn fixture(contents: &str) -> Vec<u8> {
    let text: String = contents.split_ascii_whitespace().collect();
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}
const HELLO: &str = include_str!("../../../protocol/fixtures/pvs9.hex");
const EYES: &str = include_str!("../../../protocol/fixtures/xrf2.hex");
const HEAD: &str = include_str!("../../../protocol/fixtures/pos1.hex");
const FRAME: &str = include_str!("../../../protocol/fixtures/frm9.hex");

#[test]
fn fixed_packets_match_reference() -> io::Result<()> {
    let h = Hello::read(&mut fixture(HELLO).as_slice())?;
    assert_eq!(h, Hello::default());
    let o = Optics::read(&mut fixture(EYES).as_slice())?;
    assert_eq!(o.0[0][4], -0.032);
    assert_eq!(o.0[1][4], 0.032);
    let p = Pose::read(&mut fixture(HEAD).as_slice())?;
    assert_eq!((p.id, p.sample_ns, p.values[1]), (1, 1_000_000_000, 1.6));
    let mut buf = Vec::new();
    h.write(&mut buf)?;
    o.write(&mut buf)?;
    p.write(&mut buf)?;
    assert_eq!(buf, [fixture(HELLO), fixture(EYES), fixture(HEAD)].concat());
    Ok(())
}

struct Fragmented<'a>(&'a [u8]);
impl Read for Fragmented<'_> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let n = b.len().min(7);
        self.0.read(&mut b[..n])
    }
}
#[test]
fn complete_frame_survives_fragmentation_and_recompression() -> io::Result<()> {
    let b = fixture(FRAME);
    let f = Frame::read(&mut Fragmented(&b))?;
    assert_eq!(f.pose, Pose::read(&mut fixture(HEAD).as_slice())?);
    assert_eq!(f.focus, [[1440, 1332]; 2]);
    assert_eq!(f.opacity, 256);
    assert_eq!(f.aux.len(), AUX_BYTES);
    assert_eq!(f.aux[0], 255);
    assert!(f.aux[1..].iter().all(|&v| v == 0));
    let mut out = Vec::new();
    f.write(&mut out)?;
    let mut reader = out.as_slice();
    assert_eq!(Frame::read(&mut reader)?, f);
    assert!(reader.is_empty());
    Ok(())
}
#[test]
fn cached_opaque_plane_does_not_hide_mask_changes() -> io::Result<()> {
    let mut f = Frame::read(&mut fixture(FRAME).as_slice())?;
    f.aux = [255, 0].repeat(AUX_BYTES / 2);
    for value in [0, 0, 23, 0] {
        f.aux[AUX_BYTES - 1] = value;
        let mut data = Vec::new();
        f.write(&mut data)?;
        assert_eq!(Frame::read(&mut data.as_slice())?, f);
    }
    Ok(())
}
#[test]
fn invalid_optics_or_pose_are_rejected() {
    for (offset, value) in [(4, 0.5f32), (20, -0.11), (48, f32::INFINITY), (44, 0.75)] {
        let mut o = fixture(EYES);
        o[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
        assert!(Optics::read(&mut o.as_slice()).is_err());
    }
    for (offset, value) in [(20, f32::NAN), (44, 0.9), (48, 0.01)] {
        let mut p = fixture(HEAD);
        p[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
        assert!(Pose::read(&mut p.as_slice()).is_err());
    }
    let mut h = fixture(HELLO);
    h[12] = 128; // Negative zero is not a request for stereo calibration.
    assert!(Hello::read(&mut h.as_slice()).is_err());
    let mut o = fixture(EYES);
    o[3] = b'9';
    assert!(Optics::read(&mut o.as_slice()).is_err());
}
#[test]
fn reject_corrupt_truncated_and_unnegotiated_frames() {
    let b = fixture(FRAME);
    for len in [0, 4, 64, 123, 124, 125, b.len() - 1] {
        assert!(Frame::read(&mut &b[..len]).is_err());
    }
    for (offset, val) in [
        (28, MAX_HEVC + 1),
        (28, 0),
        (120, MAX_AUX + 1),
        (120, 0),
        (80, 35),
        (92, 2700),
        (96, 257),
        (100, 1),
        (116, 8),
        (124, 0),
    ] {
        let mut bad = b.clone();
        bad[offset..offset + 4].copy_from_slice(&(val as u32).to_be_bytes());
        assert!(
            Frame::read(&mut bad.as_slice()).is_err(),
            "accepted field at byte {offset}"
        );
    }
    let mut bad = b.clone();
    let len = u32::from_be_bytes(b[120..124].try_into().unwrap());
    bad[120..124].copy_from_slice(&(len + 1).to_be_bytes());
    bad.insert(124 + len as usize, 0);
    assert!(Frame::read(&mut bad.as_slice()).is_err()); // trailing data inside zlib
}
