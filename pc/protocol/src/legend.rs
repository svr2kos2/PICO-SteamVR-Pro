//! VID4 is one presentation unit containing two independent AVC, HEVC or AV1 access
//! units. A PVR1 slot, TCP write and recovery request always cover both eyes.
use super::{Codec, MAX_HEVC, ensure};
use std::io;

/// Check parameter sets up to the first VCL unit. Do not scan compressed slices.
pub fn is_idr(mut data: &[u8], codec: Codec) -> io::Result<bool> {
    if matches!(
        codec,
        Codec::Av1 | Codec::Av1Ten | Codec::Av1Planar8 | Codec::Av1Planar10
    ) {
        return av1_key(data);
    }
    let mut sets = 0;
    let minimum = if codec == Codec::Avc { 2 } else { 3 };
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid Annex B access unit");
    loop {
        let nal = data
            .strip_prefix(&[0, 0, 0, 1])
            .or_else(|| data.strip_prefix(&[0, 0, 1]))
            .ok_or_else(invalid)?;
        if nal.len() < minimum || nal[0] & 0x80 != 0 {
            return Err(invalid());
        }
        match codec {
            Codec::Av1 | Codec::Av1Ten | Codec::Av1Planar8 | Codec::Av1Planar10 => unreachable!(),
            Codec::Avc => match nal[0] & 31 {
                5 => return Ok(sets == 3),
                1 => return Ok(false),
                7 => sets |= 1,
                8 => sets |= 2,
                6 | 9 | 12 => (),
                _ => return Err(invalid()),
            },
            Codec::Hevc | Codec::Hevc10 | Codec::Hevc444 | Codec::HevcPlanar8 => {
                // Single-layer HEVC with a nonzero nuh_temporal_id_plus1.
                if nal[0] & 1 != 0 || nal[1] & 0xf8 != 0 || nal[1] & 7 == 0 {
                    return Err(invalid());
                }
                match nal[0] >> 1 {
                    19 | 20 => return Ok(sets == 7),
                    0..=31 => return Ok(false),
                    kind @ 32..=34 => sets |= 1 << (kind - 32),
                    35 | 38..=40 => (),
                    _ => return Err(invalid()),
                }
            }
        }
        let next = nal
            .windows(3)
            .position(|x| x == [0, 0, 1])
            .ok_or_else(invalid)?;
        if next < minimum {
            return Err(invalid());
        }
        data = &nal[next..];
    }
}

// NVENC low-overhead AV1, single layer, one displayed frame per eye.
// Skip tile payloads by OBU size, including padded LEB128 encodings.
fn av1_key(mut data: &[u8]) -> io::Result<bool> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid VID4 AV1 unit");
    let mut sequence = false;
    let mut frame = None;
    let mut tiles = false;
    while !data.is_empty() {
        let header = data[0];
        if header & 0x87 != 2 {
            return Err(invalid());
        }
        data = &data[1..];
        let mut size = 0u64;
        let mut shift = 0;
        loop {
            let (&v, rest) = data.split_first().ok_or_else(invalid)?;
            data = rest;
            size |= u64::from(v & 127) << shift;
            if v & 128 == 0 {
                break;
            }
            shift += 7;
            if shift >= 56 {
                return Err(invalid());
            }
        }
        if size > data.len() as u64 {
            return Err(invalid());
        }
        let (body, rest) = data.split_at(size as usize);
        data = rest;
        match (header >> 3) & 15 {
            // Main profile, normal video sequence header.
            1 if frame.is_none() && body.len() >= 4 && body[0] & 0xf8 == 0 => sequence = true,
            2 if frame.is_none() && body.is_empty() => (),
            kind @ (3 | 6) if frame.is_none() && body.len() >= 2 => {
                // show_existing_frame=0, frame_type=KEY/INTER, show_frame=1
                if !matches!(body[0] >> 4, 1 | 3) {
                    return Err(invalid());
                }
                frame = Some(sequence && body[0] >> 4 == 1);
                tiles = kind == 6;
            }
            4 if frame.is_some() && !body.is_empty() => tiles = true,
            5 | 15 => (),
            _ => return Err(invalid()),
        }
    }
    frame.filter(|_| tiles).ok_or_else(invalid)
}

/// The final LE length is part of the opaque video payload, not the FRM9 header.
pub fn split_pair(bytes: &[u8]) -> io::Result<(&[u8], &[u8])> {
    ensure(
        (14..=MAX_HEVC).contains(&bytes.len()),
        "invalid VID4 length",
    )?;
    let (payload, left) = bytes.split_last_chunk::<4>().unwrap();
    let at = u32::from_le_bytes(*left) as usize;
    ensure((5..=payload.len() - 5).contains(&at), "invalid VID4 split")?;
    Ok(payload.split_at(at))
}

/// Always check both eyes, even when the left is predictive.
pub fn pair_is_idr(bytes: &[u8], codec: Codec) -> io::Result<bool> {
    let (left, right) = split_pair(bytes)?;
    Ok(is_idr(left, codec)? & is_idr(right, codec)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pair(l: &[u8], r: &[u8]) -> Vec<u8> {
        [l, r, &(l.len() as u32).to_le_bytes()].concat()
    }
    #[test]
    fn stereo_recovery_requires_both_parameter_sets_and_idrs() {
        let key = &[0, 0, 0, 1, 0x67, 42, 0, 0, 1, 0x68, 1, 0, 0, 0, 1, 0x65, 1];
        let pred = &[0, 0, 1, 0x41, 42];
        assert_eq!(split_pair(&pair(key, pred)).unwrap(), (&key[..], &pred[..]));
        assert!(pair_is_idr(&pair(key, key), Codec::Avc).unwrap());
        for p in [pair(key, pred), pair(pred, key), pair(key, &key[6..])] {
            assert!(!pair_is_idr(&p, Codec::Avc).unwrap());
        }
        for p in [
            pair(pred, &[0; 6]),
            pair(&[], key),
            pair(key, &[]),
            vec![255; 20],
            vec![],
        ] {
            assert!(pair_is_idr(&p, Codec::Avc).is_err());
        }
    }

    #[test]
    fn av1_recovery_checks_both_sequences_and_skips_sized_obus() {
        let key = &[0x12, 0, 0x0a, 4, 0, 0, 0, 0, 0x32, 0x82, 0, 0x10, 0];
        let pred = &[0x32, 3, 0x30, 0, 1];
        assert!(pair_is_idr(&pair(key, key), Codec::Av1).unwrap());
        for right in [&key[8..], pred] {
            assert!(!pair_is_idr(&pair(key, right), Codec::Av1).unwrap());
        }
        for bad in [
            &key[..12],
            &[0x32, 0xff, 0xff, 0xff, 0xff],
            &[0x32, 3, 0x80, 0, 1],
            &[0, 0, 1, 0x41, 1],
        ] {
            assert!(pair_is_idr(&pair(pred, bad), Codec::Av1).is_err());
        }
    }

    #[test]
    fn hevc_recovery_requires_two_complete_idrs_and_the_negotiated_codec() {
        let key = &[
            0, 0, 0, 1, 64, 1, 5, 0, 0, 1, 66, 1, 3, 0, 0, 1, 68, 1, 5, 0, 0, 1, 38, 1, 2,
        ];
        let mut right = *key;
        right[22] = 40;
        let pred = &[0, 0, 1, 2, 1, 5];
        let avc = &[0, 0, 1, 0x41, 42];
        assert!(pair_is_idr(&pair(key, &right), Codec::Hevc).unwrap());
        assert!(!pair_is_idr(&pair(&key[7..], key), Codec::Hevc).unwrap());
        assert!(!pair_is_idr(&pair(key, pred), Codec::Hevc).unwrap());
        assert!(pair_is_idr(&pair(pred, avc), Codec::Hevc).is_err());
        assert!(pair_is_idr(&pair(key, key), Codec::Avc).is_err());
        right[23] = 0;
        assert!(pair_is_idr(&pair(key, &right), Codec::Hevc).is_err());
    }
}
