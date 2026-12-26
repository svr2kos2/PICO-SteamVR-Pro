//! PSA1 server for an already paired peer. No device I/O. The caller supplies
//! the dedicated audio secret and a stream with finite read/write deadlines.
//! On authentication, transport or counter failure, discard the session.
use super::ensure;
use ring::{
    aead, hmac,
    rand::{SecureRandom, SystemRandom},
};
use std::io::{self, Read, Write};

pub const DOWN: u8 = 1;
pub const UP: u8 = 2;
/// 10 ms of little-endian PCM16 at 48 kHz.
pub const MONO: usize = 480 * 2;
pub const STEREO: usize = MONO * 2;
const MAGIC: &[u8; 4] = b"PSA1";

fn failure(_: ring::error::Unspecified) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "PSA1 authentication or key error",
    )
}

struct Direction {
    key: aead::LessSafeKey,
    index: u64,
    bytes: usize,
}
impl Direction {
    fn new(material: &[u8], bytes: usize) -> io::Result<Self> {
        let key = aead::UnboundKey::new(&aead::AES_256_GCM, material).map_err(failure)?;
        Ok(Self {
            key: aead::LessSafeKey::new(key),
            index: 0,
            bytes,
        })
    }
    fn nonce(&mut self) -> io::Result<aead::Nonce> {
        let mut bytes = [0_u8; 12];
        bytes[4..].copy_from_slice(&self.index.to_be_bytes());
        self.index = self
            .index
            .checked_add(1)
            .ok_or_else(|| io::Error::other("PSA1 counter exhausted"))?;
        Ok(aead::Nonce::assume_unique_for_key(bytes))
    }
}

pub struct Downlink(Direction);
pub struct Uplink(Direction);

impl Downlink {
    /// Empty authenticated heartbeats are required when playback is disabled.
    pub fn send(&mut self, out: &mut impl Write, pcm: &[u8]) -> io::Result<()> {
        ensure(pcm.len() == self.0.bytes, "wrong stereo packet length")?;
        let mut block = Vec::with_capacity(pcm.len() + aead::AES_256_GCM.tag_len());
        block.extend_from_slice(pcm);
        let nonce = self.0.nonce()?;
        self.0
            .key
            .seal_in_place_append_tag(nonce, aead::Aad::from(MAGIC), &mut block)
            .map_err(failure)?;
        out.write_all(&block)
    }
}
impl Uplink {
    pub fn receive(&mut self, input: &mut impl Read) -> io::Result<Vec<u8>> {
        let mut block = vec![0; self.0.bytes + aead::AES_256_GCM.tag_len()];
        input.read_exact(&mut block)?;
        let nonce = self.0.nonce()?;
        self.0
            .key
            .open_in_place(nonce, aead::Aad::from(MAGIC), &mut block)
            .map_err(failure)?;
        block.truncate(self.0.bytes);
        Ok(block)
    }
}

pub struct Session {
    pub accepted: u8,
    pub down: Downlink,
    pub up: Uplink,
}

pub fn negotiate(
    stream: &mut (impl Read + Write),
    secret: &[u8; 32],
    offered: u8,
) -> io::Result<Session> {
    ensure(
        (1..=3).contains(&offered),
        "PSA1 needs at least one enabled direction",
    )?;
    let mut hello = [0u8; 21];
    hello[..4].copy_from_slice(MAGIC);
    SystemRandom::new()
        .fill(&mut hello[4..20])
        .map_err(failure)?;
    hello[20] = offered;
    stream.write_all(&hello)?;
    stream.flush()?;
    let mut answer = [0; 17];
    let mut proof = [0; 32];
    stream.read_exact(&mut answer)?;
    stream.read_exact(&mut proof)?;
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
    let message = |label: &[u8]| [label, &hello, &answer].concat();
    hmac::verify(&key, &message(b"client"), &proof).map_err(failure)?;
    let accepted = answer[16];
    ensure(
        accepted != 0 && accepted & !offered == 0,
        "invalid negotiated audio directions",
    )?;
    let derive = |label: &[u8]| hmac::sign(&key, &message(label));
    let down = Downlink(Direction::new(
        derive(b"down").as_ref(),
        if accepted & DOWN != 0 { STEREO } else { 0 },
    )?);
    let up = Uplink(Direction::new(
        derive(b"up").as_ref(),
        if accepted & UP != 0 { MONO } else { 0 },
    )?);
    stream.write_all(derive(b"server").as_ref())?;
    stream.flush()?;
    Ok(Session { accepted, down, up })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    #[test]
    fn disabled_or_untrusted_peer_never_gets_an_audio_session() {
        let mut input = Cursor::new(vec![0; 128]);
        assert!(negotiate(&mut input, &[3; 32], 0).is_err());
        assert_eq!(input.position(), 0);
        assert!(negotiate(&mut input, &[3; 32], DOWN | UP).is_err());
        assert_eq!(input.position(), 70);
    }
    #[test]
    fn authenticated_blocks_and_empty_heartbeats() -> io::Result<()> {
        for size in [0, MONO, STEREO] {
            let make = || Direction::new(&[4; 32], size).unwrap();
            let mut tx = Downlink(make());
            let mut rx = Uplink(make());
            let mut packet = Vec::new();
            assert!(tx.send(&mut packet, &[1]).is_err());
            tx.send(&mut packet, &vec![3; size])?;
            assert_eq!(packet.len(), size + 16);
            assert_eq!(rx.receive(&mut packet.as_slice())?, vec![3; size]);
            assert!(rx.receive(&mut packet.as_slice()).is_err());
            packet[0] ^= 1;
            assert!(Uplink(make()).receive(&mut packet.as_slice()).is_err());
            assert!(Uplink(make()).receive(&mut &packet[..size + 15]).is_err());
        }
        Ok(())
    }
}
