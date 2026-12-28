//! Local SteamVR integration check. With the desktop listener running, pass
//! an optional new .h264 or .h265 path for the left eye. The right eye is
//! written to a sibling file with .right before the extension. A second path logs
//! AADT centers per frame. A second run within 30s exercises reconnect.
use psvrp_protocol::{AadtProfile, Codec, Frame, Gaze, Optics, Pose, VideoLayout, legend};
use std::{
    env,
    fs::File,
    io::{self, BufWriter, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpStream},
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const FRAMES: u64 = 150;
const RATE: u64 = 90;

fn invalid(reason: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.into())
}

fn poses(
    mut socket: TcpStream,
    stop: &AtomicBool,
    samples: &Mutex<Vec<u64>>,
    deadline: Instant,
    ipd: f32,
    eye_tracking: bool,
) -> io::Result<()> {
    let start = Instant::now();
    // An independent epoch per connection exposes stale frames after a
    // reconnect. Only the monotonic clock advances this synthetic clock.
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos() as u64;
    let mut id = 1;
    while !stop.load(Ordering::Relaxed) {
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let elapsed = start.elapsed();
        let t = elapsed.as_secs_f32();
        let yaw = (1.3 * t).sin() * 0.12;
        let sample_ns = epoch + elapsed.as_nanos() as u64;
        let pose = Pose {
            id,
            sample_ns,
            values: [0.04 * t.sin(), 1.65, 0., 0., yaw.sin(), 0., yaw.cos(), ipd],
        };
        // Publish ownership and the exact timestamp together. The server
        // may render several frames for one sample or skip older samples.
        {
            let mut sent = samples.lock().unwrap();
            let mut packet = Vec::with_capacity(80);
            pose.write(&mut packet)?;
            if eye_tracking {
                let angle = yaw + 0.22 * (2.4 * t).sin();
                Gaze {
                    sample_ns,
                    rotation: [0., angle.sin(), 0., angle.cos()],
                }
                .write(&mut packet)?;
            }
            socket.write_all(&packet)?;
            sent.push(sample_ns);
        }
        let next = start + Duration::from_nanos(id * 1_000_000_000 / RATE);
        thread::sleep(next.saturating_duration_since(Instant::now()));
        id += 1;
    }
    Ok(())
}

fn verify(
    frame: &Frame,
    codec: Codec,
    expected: u64,
    samples: &[u64],
    last_ns: u64,
) -> io::Result<()> {
    if frame.id != expected {
        return Err(invalid(format!(
            "FRM9 sequence: expected {expected}, received {}",
            frame.id
        )));
    }
    if samples.get((frame.pose.id - 1) as usize) != Some(&frame.pose.sample_ns)
        || frame.pose.sample_ns < last_ns
    {
        return Err(invalid(format!(
            "FRM9 {}: unmatched or regressing POS1 id={} ns={} previous_ns={} sent={}",
            frame.id,
            frame.pose.id,
            frame.pose.sample_ns,
            last_ns,
            samples.len()
        )));
    }
    if !legend::pair_is_idr(&frame.hevc, codec)? && expected == 1 {
        return Err(invalid("VID4 must begin with a stereo IDR pair"));
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let first = args.next();
    let timing = first.as_deref() == Some(std::ffi::OsStr::new("--timing"));
    let output = first.filter(|_| !timing).map(PathBuf::from);
    let mut metadata = args
        .next()
        .map(File::create_new)
        .transpose()?
        .map(BufWriter::new);
    let frames = if timing {
        1620 // 18 seconds at 90 Hz for the timing probe, no video dump.
    } else if metadata.is_some() {
        480
    } else {
        FRAMES
    };
    let start = Instant::now();
    let deadline = start + Duration::from_secs(60);
    let mut stream =
        TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, 9944).into(), Duration::from_secs(3))?;
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(b"PSP5")?;
    let (layout, eye_tracking) = VideoLayout::read_offer(&mut stream)?;
    if !layout.legend_plus {
        return Err(invalid("expected a VID4 stereo stream"));
    }
    let profile = AadtProfile::new(layout.render_width)?.with_codec(layout.codec);
    let mut dump = if let Some(path) = output {
        let ext = match layout.codec {
            Codec::Avc => "h264",
            Codec::Hevc => "h265",
        };
        if path.extension().is_some_and(|e| e != ext) {
            return Err(invalid(format!("negotiated stream requires .{ext}")));
        }
        Some((
            BufWriter::new(File::create_new(&path)?),
            BufWriter::new(File::create_new(
                path.with_extension(format!("right.{ext}")),
            )?),
        ))
    } else {
        None
    };
    // Consume the audio offer without connecting any audio endpoint.
    let mut audio = [0; 40];
    stream.read_exact(&mut audio)?;
    if &audio[..4] != b"AUD1" {
        return Err(invalid("missing AUD1 offer"));
    }
    let hello = layout.hello()?;
    let offset = hello.ipd * 0.5;
    let optics = Optics([
        [-1.14, 1.02, 1.08, -1.08, -offset, 0., 0., 0., 0., 0., 1.],
        [-1.02, 1.14, 1.08, -1.08, offset, 0., 0., 0., 0., 0., 1.],
    ]);
    optics.write(&mut stream)?;
    if Optics::read(&mut stream)? != optics {
        return Err(invalid("XRF2 mismatch"));
    }
    println!(
        "PVS9 {}x{} {} Hz, XRF2 confirmed, {layout:?} eye_tracking={eye_tracking}",
        hello.width, hello.height, hello.fps
    );
    stream.set_read_timeout(Some(deadline.saturating_duration_since(Instant::now())))?;
    let tx = stream.try_clone()?;
    let samples = Mutex::new(Vec::with_capacity(5400));
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        let sender = scope.spawn(|| {
            let result = poses(tx, &stop, &samples, deadline, hello.ipd, eye_tracking);
            if result.is_err() {
                let _ = stream.shutdown(Shutdown::Both);
            }
            result
        });
        let result = (|| -> io::Result<()> {
            let mut input = &stream;
            let mut previous = 0;
            let mut bytes = 0;
            let mut first = None;
            let mut min = u32::MAX;
            let mut max = 0;
            let mut gazes = 0;
            for number in 1..=frames {
                let (frame, _) = Frame::read_aadt(&mut input, profile, false)?;
                verify(
                    &frame,
                    profile.codec,
                    number,
                    &samples.lock().unwrap(),
                    previous,
                )?;
                if (frame.flags & 2 == 0) != layout.foveated() {
                    return Err(invalid("wrong FRM9 sampling mode"));
                }
                if frame.focus_ns != 0 {
                    if !layout.foveated()
                        || !eye_tracking
                        || samples
                            .lock()
                            .unwrap()
                            .binary_search(&frame.focus_ns)
                            .is_err()
                    {
                        return Err(invalid("unmatched EYE1 timestamp"));
                    }
                    min = min.min(frame.focus[0][0]);
                    max = max.max(frame.focus[0][0]);
                    gazes += 1;
                }
                previous = frame.pose.sample_ns;
                bytes += frame.hevc.len();
                if let Some((left, right)) = &mut dump {
                    let (l, r) = legend::split_pair(&frame.hevc)?;
                    left.write_all(l)?;
                    right.write_all(r)?;
                }
                if let Some(csv) = &mut metadata {
                    let [[lx, ly], [rx, ry]] = frame.focus;
                    writeln!(
                        csv,
                        "{},{},{},{},{lx},{ly},{rx},{ry}",
                        hello.width, hello.height, layout.inner, layout.outer
                    )?;
                }
                if number == 1 {
                    first = Some(Instant::now());
                    println!(
                        "first stereo {:?} pair {:.3}s, pose {}, {} bytes",
                        profile.codec,
                        start.elapsed().as_secs_f64(),
                        frame.pose.id,
                        frame.hevc.len()
                    );
                }
            }
            if let Some((left, right)) = &mut dump {
                left.flush()?;
                right.flush()?;
            }
            if let Some(csv) = &mut metadata {
                csv.flush()?;
            }
            if layout.foveated() && eye_tracking {
                println!("synthetic gaze {gazes}/{frames} left focus x {min}..{max}");
                if gazes < 2 || max - min < 25 {
                    return Err(invalid("gaze did not move"));
                }
            }
            let seconds = first.unwrap().elapsed().as_secs_f64();
            println!(
                "{frames} FRM9 verified, {bytes} stereo payload bytes, {:.2} received fps",
                (frames - 1) as f64 / seconds
            );
            Ok(())
        })();
        stop.store(true, Ordering::Relaxed);
        let _ = stream.shutdown(Shutdown::Both);
        let sent = sender
            .join()
            .map_err(|_| io::Error::other("pose worker panicked"))?;
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        result.or_else(|e| sent.and(Err(e)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binds_picture_to_this_connection_and_requires_first_random_access() {
        let times = [100, 200];
        let key: &[u8] = &[0, 0, 1, 103, 1, 0, 0, 1, 104, 1, 0, 0, 1, 101, 1];
        let pred: &[u8] = &[0, 0, 1, 65, 1];
        let mut frame = Frame {
            id: 1,
            pose: Pose {
                id: 1,
                sample_ns: 100,
                values: [0., 1.65, 0., 0., 0., 0., 1., 0.064],
            },
            pc_us: 0,
            encode_us: 0,
            focus_ns: 0,
            focus: [[2602; 2]; 2],
            opacity: 256,
            flags: 0,
            aux: vec![],
            // Minimal synthetic NAL headers, not a decodable bitstream.
            hevc: [key, key, &(key.len() as u32).to_le_bytes()].concat(),
        };
        verify(&frame, Codec::Avc, 1, &times, 0).unwrap();
        assert!(verify(&frame, Codec::Avc, 1, &[300, 400], 0).is_err());
        assert!(verify(&frame, Codec::Avc, 1, &times, 200).is_err());
        assert!(verify(&frame, Codec::Avc, 2, &times, 0).is_err());
        frame.hevc = [key, pred, &(key.len() as u32).to_le_bytes()].concat();
        assert!(verify(&frame, Codec::Avc, 1, &times, 0).is_err());
        frame.id = 2;
        verify(&frame, Codec::Avc, 2, &times, 100).unwrap();
        frame.hevc.truncate(6);
        assert!(verify(&frame, Codec::Avc, 2, &times, 100).is_err());
    }
}
