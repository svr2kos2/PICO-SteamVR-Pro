//! VID4 is one presentation unit containing two independent AVC access
//! units. A PVR1 slot, TCP write and recovery request always cover both eyes.
use super::{MAX_HEVC, ensure};
use std::io;

pub fn valid_focus(eye: [u32; 2]) -> bool {
    eye.into_iter()
        .all(|x| (1527..=3652).contains(&x) && x % 25 == 2)
}

fn idr(mut data: &[u8]) -> io::Result<bool> {
    let mut sets = 0;
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid VID4 AVC access unit");
    loop {
        let nal = data
            .strip_prefix(&[0, 0, 0, 1])
            .or_else(|| data.strip_prefix(&[0, 0, 1]))
            .ok_or_else(invalid)?;
        if nal.len() < 2 || nal[0] & 0x80 != 0 {
            return Err(invalid());
        }
        match nal[0] & 31 {
            5 => return Ok(sets == 3),
            1 => return Ok(false),
            7 => sets |= 1,
            8 => sets |= 2,
            6 | 9 | 12 => (),
            _ => return Err(invalid()),
        }
        let next = nal
            .windows(3)
            .position(|x| x == [0, 0, 1])
            .ok_or_else(invalid)?;
        if next < 2 {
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
pub fn pair_is_idr(bytes: &[u8]) -> io::Result<bool> {
    let (left, right) = split_pair(bytes)?;
    Ok(idr(left)? & idr(right)?)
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
        assert!(pair_is_idr(&pair(key, key)).unwrap());
        for p in [pair(key, pred), pair(pred, key), pair(key, &key[6..])] {
            assert!(!pair_is_idr(&p).unwrap());
        }
        for p in [
            pair(pred, &[0; 6]),
            pair(&[], key),
            pair(key, &[]),
            vec![255; 20],
            vec![],
        ] {
            assert!(pair_is_idr(&p).is_err());
        }
        assert!(valid_focus([1527, 3652]));
        assert!(!valid_focus([1527, 3651]));
        assert!(!valid_focus([1502, 3677]));
    }
}
