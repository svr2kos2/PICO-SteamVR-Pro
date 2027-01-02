use psvrp_protocol::{AUX_BYTES, AadtProfile, Frame, Hello, MAX_AUX, MAX_HEVC, Optics, Pose};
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

#[test]
fn vid4_negotiates_vrs_and_hand_tracking() -> io::Result<()> {
    let mut request = fixture(EYES);
    let eyes = Optics::read(&mut request.as_slice())?;
    for (magic, vrs) in [
        (b"XRD0", false),
        (b"XRD1", true),
        (b"XRH0", false),
        (b"XRH1", true),
    ] {
        request[..4].copy_from_slice(magic);
        assert_eq!(
            Optics::read_vid4_request(&mut Fragmented(&request))?,
            (eyes, vrs, magic.starts_with(b"XRH"))
        );
    }
    assert!(Optics::read(&mut request.as_slice()).is_err());
    assert!(Optics::read_vid4_request(&mut &request[..91]).is_err());
    request[..4].copy_from_slice(b"XRV2");
    assert!(Optics::read_vid4_request(&mut request.as_slice()).is_err());
    request[..4].copy_from_slice(b"XRV1");
    request[4..8].copy_from_slice(&f32::NAN.to_be_bytes());
    assert!(Optics::read_vid4_request(&mut request.as_slice()).is_err());
    Ok(())
}

#[test]
fn dual_avc_keeps_pose_focus_and_eyes_together() -> io::Result<()> {
    let mut f = Frame::read(&mut fixture(FRAME).as_slice())?;
    f.focus = [[1527, 2602], [3652, 2627]];
    f.flags = 0;
    let left = [0, 0, 0, 1, 0x41, 0x80];
    let right = [0, 0, 1, 0x41, 0xA0];
    f.hevc = [&left[..], &right, &(left.len() as u32).to_le_bytes()].concat();
    let mut buf = vec![];
    f.write_legend(&mut buf)?;
    assert!(Frame::read(&mut buf.as_slice()).is_err());
    assert_eq!(Frame::read_legend(&mut Fragmented(&buf))?, f);
    let profile = AadtProfile::LEGEND_PLUS;
    let (disabled, vrs) = Frame::read_aadt(&mut Fragmented(&buf), profile, true)?;
    assert!(!vrs);
    assert_eq!(disabled, f);
    let mut enabled = Vec::new();
    f.write_aadt(&mut enabled, profile, true)?;
    assert!(Frame::read_legend(&mut enabled.as_slice()).is_err());
    let (decoded, vrs) = Frame::read_aadt(&mut Fragmented(&enabled), profile, true)?;
    assert!(vrs);
    assert_eq!(decoded, f);
    assert_eq!(enabled[119], 24);
    let mut pipelined = vec![];
    f.write_pipelined(&mut pipelined, profile, true)?;
    assert_eq!(&pipelined[..4], b"XSP1");
    assert_eq!(&pipelined[4..8], &(left.len() as u32).to_be_bytes());
    assert_eq!(&pipelined[8..], enabled);
    let mut bad = Frame::read_legend(&mut buf.as_slice())?;
    *bad.hevc.last_mut().unwrap() = 0xff;
    let mut out = vec![];
    assert!(bad.write_pipelined(&mut out, profile, true).is_err());
    assert!(out.is_empty());
    enabled[119] ^= 16;
    assert_eq!(enabled, buf);
    for flags in [0, 9, 16, 25, 40] {
        enabled[119] = flags;
        assert!(Frame::read_aadt(&mut enabled.as_slice(), profile, true).is_err());
    }
    *buf.last_mut().unwrap() = 0xff;
    assert!(Frame::read_legend(&mut buf.as_slice()).is_err());
    f.focus[0][0] += 1;
    assert!(f.write_legend(&mut vec![]).is_err());
    for (size, center) in AadtProfile::SIZES
        .into_iter()
        .zip([869, 960, 1109, 1296, 1550, 1750, 2150, 2602])
    {
        let p = AadtProfile::new(size)?;
        f.focus = [[center; 2]; 2];
        buf.clear();
        f.write_aadt(&mut buf, p, true)?;
        let (decoded, vrs) = Frame::read_aadt(&mut buf.as_slice(), p, true)?;
        assert!(vrs);
        assert_eq!(decoded, f);
        if p != profile {
            assert!(Frame::read_aadt(&mut buf.as_slice(), profile, true).is_err());
        }
        buf[95] ^= 1;
        assert!(Frame::read_aadt(&mut buf.as_slice(), p, true).is_err());
    }
    Ok(())
}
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
fn only_explicit_psp4_writes_may_set_the_rotation_bit() -> io::Result<()> {
    let mut f = Frame::read(&mut fixture(FRAME).as_slice())?;
    let mut reference = Vec::new();
    f.write(&mut reference)?;
    let mut live = Vec::new();
    f.write_with_rotation(&mut live, true)?;
    assert!(Frame::read(&mut live.as_slice()).is_err());
    live[119] ^= 8;
    assert_eq!(live, reference);
    for unknown in [8, 16, u32::MAX] {
        f.flags = unknown;
        let mut bytes = Vec::new();
        assert!(f.write(&mut bytes).is_err());
        assert!(f.write_with_rotation(&mut bytes, true).is_err());
        assert!(bytes.is_empty());
    }
    Ok(())
}
#[test]
fn cached_opaque_plane_does_not_hide_mask_changes() -> io::Result<()> {
    let mut f = Frame::read(&mut fixture(FRAME).as_slice())?;
    f.aux = Frame::opaque_aux();
    let mut canonical = Vec::new();
    f.write(&mut canonical)?;
    for value in [0, 0, 23, 0] {
        f.aux.to_mut()[AUX_BYTES - 1] = value;
        assert_eq!(Frame::opaque_aux()[AUX_BYTES - 1], 0);
        let mut data = Vec::new();
        f.write(&mut data)?;
        assert_eq!(data == canonical, value == 0);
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

#[test]
fn psv1_features_have_a_fixed_big_endian_layout() -> io::Result<()> {
    use psvrp_protocol::Features;
    let mut wire = Vec::new();
    Features::new(0x7ff)?.write(&mut wire)?;
    assert_eq!(wire, b"PSV1\x00\x00\x07\xff");
    assert!(Features::read(&mut Fragmented(&wire))?.has(Features::FLOOR));
    for bit in 0..11 {
        let flags = 1 << bit | Features::HEVC;
        let mut wire = Vec::new();
        Features::new(flags)?.write(&mut wire)?;
        assert_eq!(
            Features::read(&mut Fragmented(&wire))?,
            Features::new(flags)?
        );
    }
    for invalid in [Features::TEN_BIT, Features::PLANAR, 1 << 11, u32::MAX] {
        assert!(Features::new(invalid).is_err());
    }
    Ok(())
}
