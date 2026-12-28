//! VID4 is one presentation unit containing two independent AVC or HEVC access
//! units. A PVR1 slot, TCP write and recovery request always cover both eyes.
use super::{Codec, MAX_HEVC, ensure};
use std::io;

/// Check parameter sets up to the first VCL unit. Do not scan compressed slices.
pub fn is_idr(mut data: &[u8], codec: Codec) -> io::Result<bool> {
    let mut sets = 0;
    let minimum = if codec == Codec::Hevc { 3 } else { 2 };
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
            Codec::Avc => match nal[0] & 31 {
                5 => return Ok(sets == 3),
                1 => return Ok(false),
                7 => sets |= 1,
                8 => sets |= 2,
                6 | 9 | 12 => (),
                _ => return Err(invalid()),
            },
            Codec::Hevc => {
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
