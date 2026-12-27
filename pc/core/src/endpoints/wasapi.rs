//! Shared-mode WASAPI. The Windows audio engine converts sample rates and
//! channel layouts. No session or endpoint volume is changed.
use std::{
    collections::VecDeque,
    io, ptr, slice,
    time::{Duration, Instant},
};
use windows::Win32::{
    Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient,
        IAudioClient, IAudioRenderClient, IMMDevice, WAVE_FORMAT_PCM, WAVEFORMATEX,
    },
    System::Com::CLSCTX_INPROC_SERVER,
};

const FRAMES: u32 = 480;
const BYTES: usize = 4 * FRAMES as usize;
const FORMAT: WAVEFORMATEX = WAVEFORMATEX {
    wFormatTag: WAVE_FORMAT_PCM as u16,
    nChannels: 2,
    nSamplesPerSec: 48000,
    nAvgBytesPerSec: 192000,
    nBlockAlign: 4,
    wBitsPerSample: 16,
    cbSize: 0,
};

struct Engine(IAudioClient);
impl Engine {
    fn open(device: &IMMDevice, flags: u32) -> io::Result<Self> {
        // SAFETY: device is a live render endpoint on this COM thread. The
        // fixed format and flags apply to the entire lifetime of this stream.
        unsafe {
            let client: IAudioClient = device.Activate(CLSCTX_INPROC_SERVER, None)?;
            let convert =
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                flags | convert,
                400_000,
                0,
                &FORMAT,
                None,
            )?;
            Ok(Self(client))
        }
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: same thread and COM apartment as Initialize.
        unsafe {
            let _ = self.0.Stop();
        }
    }
}

// Normalize irregular driver packets to 10 ms blocks. Keep one block of
// headroom at startup and discard stale data after a scheduler stall.
#[derive(Default)]
struct Packets(VecDeque<u8>);
impl Packets {
    fn append(&mut self, data: Option<&[u8]>, bytes: usize) {
        const MAX: usize = BYTES * 4;
        let keep = bytes.min(MAX);
        if self.0.is_empty() && bytes < 2 * BYTES {
            self.0.resize(BYTES, 0);
        }
        let excess = (self.0.len() + keep).saturating_sub(MAX);
        self.0.drain(..excess);
        if let Some(data) = data {
            self.0.extend(&data[bytes - keep..]);
        } else {
            self.0.resize(self.0.len() + keep, 0);
        }
    }
    fn take(&mut self, pcm: &mut [u8; BYTES]) {
        let count = BYTES.min(self.0.len());
        let (first, second) = self.0.as_slices();
        let n = first.len().min(count);
        pcm[..n].copy_from_slice(&first[..n]);
        pcm[n..count].copy_from_slice(&second[..count - n]);
        pcm[count..].fill(0);
        self.0.drain(..count);
    }
}

pub(super) struct Loopback {
    capture: IAudioCaptureClient,
    _engine: Engine,
    packets: Packets,
}
impl Loopback {
    pub fn open(device: &IMMDevice) -> io::Result<Self> {
        let engine = Engine::open(device, AUDCLNT_STREAMFLAGS_LOOPBACK)?;
        // SAFETY: initialized loopback client returns IAudioCaptureClient.
        unsafe {
            let capture = engine.0.GetService()?;
            engine.0.Start()?;
            Ok(Self {
                capture,
                _engine: engine,
                packets: Packets::default(),
            })
        }
    }
    pub fn read(&mut self, pcm: &mut [u8; BYTES]) -> io::Result<()> {
        // SAFETY: each nonempty GetBuffer result is accessed on its owner
        // thread and released before another packet is requested.
        unsafe {
            for _ in 0..16 {
                if self.capture.GetNextPacketSize()? == 0 {
                    break;
                }
                let mut ptr = ptr::null_mut();
                let (mut frames, mut flags) = (0, 0);
                self.capture
                    .GetBuffer(&mut ptr, &mut frames, &mut flags, None, None)?;
                if frames == 0 {
                    break;
                }
                let bytes = frames as usize * 4;
                let silent = flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;
                let data = if silent || ptr.is_null() {
                    None
                } else {
                    Some(slice::from_raw_parts(ptr, bytes))
                };
                self.packets.append(data, bytes);
                self.capture.ReleaseBuffer(frames)?;
            }
        }
        self.packets.take(pcm);
        Ok(())
    }
}

pub(super) struct Cable {
    render: IAudioRenderClient,
    engine: Engine,
    capacity: u32,
    congested: Option<Instant>,
}

fn stereo(mono: &[u8; 960], out: &mut [u8]) {
    for (&[a, b], dst) in mono
        .as_chunks::<2>()
        .0
        .iter()
        .zip(out.as_chunks_mut::<4>().0)
    {
        *dst = [a, b, a, b];
    }
}
impl Cable {
    pub fn open(device: &IMMDevice) -> io::Result<Self> {
        let engine = Engine::open(device, 0)?;
        // SAFETY: initialized shared render client, owned by this thread.
        unsafe {
            let capacity = engine.0.GetBufferSize()?;
            if capacity < FRAMES {
                return Err(io::Error::other("virtual cable buffer below 10 ms"));
            }
            let render = engine.0.GetService()?;
            engine.0.Start()?;
            Ok(Self {
                render,
                engine,
                capacity,
                congested: None,
            })
        }
    }
    pub fn write(&mut self, pcm: &[u8; 960]) -> io::Result<()> {
        // SAFETY: a successful GetBuffer lends us FRAMES stereo PCM16 frames
        // until ReleaseBuffer. This is the only writer.
        unsafe {
            if self
                .capacity
                .saturating_sub(self.engine.0.GetCurrentPadding()?)
                < FRAMES
            {
                if self.congested.get_or_insert_with(Instant::now).elapsed()
                    > Duration::from_millis(250)
                {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                return Ok(());
            }
            self.congested = None;
            let data = self.render.GetBuffer(FRAMES)?;
            stereo(pcm, slice::from_raw_parts_mut(data, BYTES));
            self.render.ReleaseBuffer(FRAMES, 0)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variable_packets_are_continuous_and_starvation_is_silent() {
        let mut packets = Packets::default();
        let mut out = [0xff; BYTES];
        packets.take(&mut out);
        assert_eq!(out, [0; BYTES]);
        packets.append(Some(&[1; BYTES / 2]), BYTES / 2);
        packets.take(&mut out);
        assert_eq!(out, [0; BYTES]);
        packets.append(Some(&[2; BYTES]), BYTES);
        packets.take(&mut out);
        assert_eq!(&out[..BYTES / 2], &[1; BYTES / 2]);
        assert_eq!(&out[BYTES / 2..], &[2; BYTES / 2]);
        packets.append(None, BYTES);
        packets.take(&mut out);
        assert_eq!(&out[..BYTES / 2], &[2; BYTES / 2]);
        assert_eq!(&out[BYTES / 2..], &[0; BYTES / 2]);
        packets.take(&mut out);
        assert_eq!(out, [0; BYTES]);
    }

    #[test]
    fn stalled_sender_discards_oldest_audio() {
        let mut packets = Packets::default();
        let mut out = [0; BYTES];
        for i in 1..=9 {
            packets.append(Some(&[i; BYTES]), BYTES);
        }
        for i in 6..=9 {
            packets.take(&mut out);
            assert_eq!(out, [i; BYTES]);
        }
        packets.append(Some(&[1; 5 * BYTES]), 5 * BYTES);
        assert_eq!(packets.0.len(), 4 * BYTES);
    }

    #[test]
    fn mono_virtual_cable_preserves_each_signed_sample() {
        let mut data = [0u8; 960];
        data[..2].copy_from_slice(&i16::MIN.to_le_bytes());
        data[958..].copy_from_slice(&i16::MAX.to_le_bytes());
        let mut out = [1; BYTES];
        stereo(&data, &mut out);
        assert_eq!(&out[..4], &[0, 128, 0, 128]);
        assert_eq!(&out[BYTES - 4..], &[255, 127, 255, 127]);
        assert!(out[4..BYTES - 4].iter().all(|&x| x == 0));
    }
}
