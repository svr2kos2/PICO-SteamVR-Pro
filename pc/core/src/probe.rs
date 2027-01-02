//! Loopback conformance test, never a LAN streaming endpoint. A synthetic
//! access unit is either replayed directly or round-tripped through PVR1.
use psvrp_protocol::{Frame, Hello, Optics, Pose};
use std::{
    io::{self, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::Path,
    thread,
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn reference() -> Result<Frame> {
    let hex: String = include_str!("../../../protocol/fixtures/frm9.hex")
        .split_ascii_whitespace()
        .collect();
    let data: Vec<_> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<std::result::Result<_, _>>()?;
    Ok(Frame::read(&mut data.as_slice())?)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn native_frame(producer: &Path, optics: Optics, pose: Pose, reference: Frame) -> Result<Frame> {
    use psvrp_channel::{Config, Host};
    use std::{
        fs::{self, File},
        process::Command,
    };
    if pose.id != 1 {
        return Err("the native test requires initial pose 1".into());
    }
    let name = format!(r"Local\PSVRP_Pro_Probe_{}", std::process::id());
    let mut host = Host::create(
        &name,
        Config {
            aadt_codec: psvrp_protocol::Codec::Hevc,
            ..Config::default()
        },
    )?;
    let file = std::env::temp_dir().join(format!("psvrp-{}.h265", std::process::id()));
    let mut output = File::create_new(&file)?;
    let run = || -> Result<Frame> {
        output.write_all(&reference.hevc)?;
        drop(output);
        host.set_optics(optics.0)?;
        let (mut session, rx) = crate::session::Session::new();
        session.track(pose)?;
        host.publish_pose(pose.id, pose.values)?;
        let started = Instant::now();
        let mut child = Command::new(producer)
            .arg("--probe")
            .arg(name)
            .arg(&file)
            .spawn()?;
        let result = (|| -> Result<Frame> {
            while started.elapsed() < Duration::from_secs(5) {
                if let Some(mut picture) = host.try_frame()? {
                    if host.applied_optics() != Some((child.id(), optics.0)) {
                        return Err("native producer did not acknowledge XRF1".into());
                    }
                    if picture.pose_id != pose.id
                        || picture.pose != pose.values
                        || !picture.keyframe
                    {
                        return Err("PVR1 returned the wrong pose or a non-IDR".into());
                    }
                    // The external probe returns its single reference image after verifying both eyes.
                    let (left, right) = psvrp_protocol::legend::split_pair(&picture.hevc)?;
                    if left != right || picture.left != [2602; 2] || picture.right != picture.left {
                        return Err("inconsistent probe pair".into());
                    }
                    picture.hevc.truncate(left.len());
                    picture.left = reference.focus[0];
                    picture.right = reference.focus[1];
                    if session.submit(picture, 0)? != crate::session::Outcome::Enqueued {
                        return Err("reference frame was dropped".into());
                    }
                    let crate::session::Output::Frame(frame) = rx.try_recv()? else {
                        return Err("unexpected layout change during probe".into());
                    };
                    if frame != (Frame { pose, ..reference }) {
                        return Err("PVR1 changed reference metadata or payload".into());
                    }
                    return Ok(frame);
                }
                if child.try_wait()?.is_some() {
                    return Err("native producer exited before publication".into());
                }
                thread::sleep(Duration::from_millis(1));
            }
            Err("PVR1 timed out".into())
        })();
        while result.is_ok()
            && child.try_wait()?.is_none()
            && started.elapsed() < Duration::from_secs(6)
        {
            thread::sleep(Duration::from_millis(2));
        }
        if child.try_wait()?.is_none() {
            let _ = child.kill();
        }
        let status = child.wait()?;
        let frame = result?;
        if !status.success() {
            return Err("native producer did not observe ACK".into());
        }
        Ok(frame)
    };
    let result = run();
    fs::remove_file(file)?;
    result
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn native_frame(_: &Path, _: Optics, _: Pose, _: Frame) -> Result<Frame> {
    Err("PVR1 requires Windows x64".into())
}

fn service(mut client: TcpStream, producer: Option<&Path>) -> Result<()> {
    client.set_nodelay(true)?;
    client.set_read_timeout(Some(Duration::from_secs(8)))?;
    client.set_write_timeout(Some(Duration::from_secs(5)))?;
    Hello::default().write(&mut client)?;
    let optics = Optics::read(&mut client)?;
    optics.write(&mut client)?;
    let pose = Pose::read(&mut client)?;
    let mut frame = reference()?;
    if let Some(exe) = producer {
        frame = native_frame(exe, optics, pose, frame)?;
    } else {
        frame.pose = pose;
    }
    frame.write(&mut client)?;
    client.flush()?;
    println!(
        "PVS9 XRF2 POS1 {}FRM9 OK ({} bytes HEVC, {} bytes RG8)",
        if producer.is_some() { "PVR1 " } else { "" },
        frame.hevc.len(),
        frame.aux.len()
    );
    Ok(())
}

pub fn serve(port: u16, producer: Option<&Path>) -> Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    listener.set_nonblocking(true)?;
    println!("LISTEN {}", listener.local_addr()?);
    io::stdout().flush()?;
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        match listener.accept() {
            Ok((client, _)) => {
                client.set_nonblocking(false)?;
                return service(client, producer);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10))
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                return Err("no loopback client within 120s".into());
            }
            Err(e) => return Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;
    fn run(serve_addr: SocketAddr) -> Result<()> {
        let mut client = TcpStream::connect(serve_addr)?;
        client.set_read_timeout(Some(Duration::from_secs(5)))?;
        assert_eq!(Hello::read(&mut client)?, Hello::default());
        let opts = Optics([
            [-1., 1., 1., -1., -0.032, 0., 0., 0., 0., 0., 1.],
            [-1., 1., 1., -1., 0.032, 0., 0., 0., 0., 0., 1.],
        ]);
        opts.write(&mut client)?;
        assert_eq!(Optics::read(&mut client)?, opts);
        let mut pose = reference()?.pose;
        pose.id = 194;
        pose.values[0] = 0.105;
        pose.write(&mut client)?;
        let frame = Frame::read(&mut client)?;
        assert_eq!(frame.pose, pose);
        assert_eq!(frame.hevc, reference()?.hevc);
        Ok(())
    }
    #[test]
    fn echo_and_frame_over_tcp() -> Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        let server = thread::spawn(move || {
            service(listener.accept().unwrap().0, None).map_err(|e| e.to_string())
        });
        run(addr)?;
        server.join().unwrap()?;
        Ok(())
    }
}
