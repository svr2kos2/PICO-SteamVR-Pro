//! Local SteamVR integration check. With the desktop listener running, pass
//! an optional new .h264 or .h265 path for the left eye. The right eye is
//! written to a sibling file with .right before the extension. A second path logs
//! AADT centers per frame. A second run within 30s exercises reconnect.
//! Prefix the paths with --switch <new render side> to negotiate XRD0, verify
//! the old frames and capture only the new layout after the PC changes tiers.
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

// One connection, one continuous FRM9 sequence. Keep both raw elementary
// streams single-resolution so the regular decoder check can consume them.
fn wait_for_switch(
    mut input: impl Read + Write,
    samples: &Mutex<Vec<u64>>,
    initial: AadtProfile,
    target: VideoLayout,
) -> io::Result<(u64, u64)> {
    let mut previous = 0;
    for number in 1..=RATE * 20 {
        let mut magic = [0; 4];
        input.read_exact(&mut magic)?;
        if &magic == b"CFG1" {
            if number == 1 || VideoLayout::read(&mut input)? != target {
                return Err(invalid("unexpected CFG1 layout or missing initial frames"));
            }
            // The sender holds this lock for each complete POS1+EYE1 write.
            let _packet = samples.lock().unwrap();
            input.write_all(b"RDY1")?;
            input.write_all(&u32::from(target.render_width).to_be_bytes())?;
            return Ok((number - 1, previous));
        }
        let mut packet = magic.as_slice().chain(&mut input);
        let (frame, _) = Frame::read_aadt(&mut packet, initial, false)?;
        verify(
            &frame,
            initial.codec,
            number,
            &samples.lock().unwrap(),
            previous,
        )?;
        previous = frame.pose.sample_ns;
    }
    Err(invalid("no CFG1 tier change within 20 seconds of video"))
}

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1).peekable();
    let switch = if args.next_if(|s| s == "--switch").is_some() {
        let size = args
            .next()
            .and_then(|s| s.to_str()?.parse().ok())
            .ok_or_else(|| invalid("missing --switch render side"))?;
        Some(AadtProfile::new(size)?)
    } else {
        None
    };
    let first = args.next();
    let timing = first.as_deref() == Some(std::ffi::OsStr::new("--timing"));
    let output = first.filter(|_| !timing).map(PathBuf::from);
    let mut metadata = args
        .next()
        .map(File::create_new)
        .transpose()?
        .map(BufWriter::new);
    let frames = if switch.is_some() {
        720 // Old swapchains, app restart and new swapchains, all after CFG1.
    } else if timing {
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
    stream.write_all(b"NEW1")?;
    let mut welcome = [0; 20];
    stream.read_exact(&mut welcome)?;
    if &welcome[..4] != b"RSM1" || welcome[4..].iter().all(|&v| v == 0) {
        return Err(invalid("missing session ID"));
    }
    use psvrp_protocol::Features;
    Features::new(Features::HEVC)?.write(&mut stream)?;
    let layout = VideoLayout::read(&mut stream)?;
    let eye_tracking = true;
    let initial = AadtProfile::new(layout.render_width)?.with_codec(layout.codec);
    let profile = switch.unwrap_or(initial).with_codec(layout.codec);
    if switch.is_some() && profile == initial {
        return Err(invalid("--switch requires a different VID4 render size"));
    }
    let mut dump = if let Some(path) = output {
        let ext = match layout.codec {
            Codec::Avc => "h264",
            Codec::Hevc | Codec::Hevc10 | Codec::Hevc444 | Codec::HevcPlanar8 => "h265",
            Codec::Av1 | Codec::Av1Ten | Codec::Av1Planar8 | Codec::Av1Planar10 => "obu",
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
    let mut request = Vec::new();
    optics.write(&mut request)?;
    request[..4].copy_from_slice(b"XRD0");
    stream.write_all(&request)?;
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
            let layout = profile.layout(layout.square_aadt);
            let hello = layout.hello()?;
            let (offset, mut previous) = if switch.is_some() {
                let result = wait_for_switch(&stream, &samples, initial, layout)?;
                println!("{} initial frames verified, CFG1/RDY1 {layout:?}", result.0);
                result
            } else {
                (0, 0)
            };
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
                    offset + number,
                    &samples.lock().unwrap(),
                    previous,
                )?;
                if offset != 0 && number == 1 && !legend::pair_is_idr(&frame.hevc, profile.codec)? {
                    return Err(invalid("first stereo pair after CFG1 is not IDR"));
                }
                if frame.flags & 2 != 0 {
                    return Err(invalid("wrong FRM9 sampling mode"));
                }
                if frame.focus_ns != 0 {
                    if samples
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
            {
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

    const KEY: &[u8] = &[0, 0, 1, 103, 1, 0, 0, 1, 104, 1, 0, 0, 1, 101, 1];

    fn first_idr() -> Frame {
        Frame {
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
            aux: vec![].into(),
            // Minimal synthetic NAL headers, not a decodable bitstream.
            hevc: [KEY, KEY, &(KEY.len() as u32).to_le_bytes()].concat(),
        }
    }

    #[test]
    fn acknowledges_only_the_requested_tier_after_a_complete_frame() -> io::Result<()> {
        let samples = Mutex::new(vec![100]);
        let mut frame = first_idr();
        frame.aux.to_mut().resize(psvrp_protocol::AUX_BYTES, 0);
        let mut bytes = vec![];
        frame.write_legend(&mut bytes)?;
        let initial = AadtProfile::LEGEND_PLUS;
        let target = AadtProfile::new(3120)?.layout(false);
        target.write_change(&mut bytes)?;
        let length = bytes.len();
        let mut wire = io::Cursor::new(bytes);
        assert!(wait_for_switch(&mut wire, &samples, initial, initial.layout(false)).is_err());
        assert_eq!(wire.get_ref().len(), length);
        wire.set_position(0);
        assert_eq!(
            wait_for_switch(&mut wire, &samples, initial, target)?,
            (1, 100)
        );
        assert_eq!(&wire.get_ref()[length..], b"RDY1\x00\x00\x0c\x30");
        Ok(())
    }

    #[test]
    fn binds_picture_to_this_connection_and_requires_first_random_access() {
        let times = [100, 200];
        let pred: &[u8] = &[0, 0, 1, 65, 1];
        let mut frame = first_idr();
        verify(&frame, Codec::Avc, 1, &times, 0).unwrap();
        assert!(verify(&frame, Codec::Avc, 1, &[300, 400], 0).is_err());
        assert!(verify(&frame, Codec::Avc, 1, &times, 200).is_err());
        assert!(verify(&frame, Codec::Avc, 2, &times, 0).is_err());
        frame.hevc = [KEY, pred, &(KEY.len() as u32).to_le_bytes()].concat();
        assert!(verify(&frame, Codec::Avc, 1, &times, 0).is_err());
        frame.id = 2;
        verify(&frame, Codec::Avc, 2, &times, 100).unwrap();
        frame.hevc.truncate(6);
        assert!(verify(&frame, Codec::Avc, 2, &times, 100).is_err());
    }
}
