//! Test-only local peer for the JVM probe. Uses synthetic silence and a
//! public test vector, never a saved device identity or recording.
use psvrp_protocol::audio::{self, DOWN, MONO, STEREO, UP};
use std::{
    io::{self, Write},
    net::{Ipv4Addr, TcpListener},
    thread,
    time::{Duration, Instant},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let port = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "0".to_owned())
        .parse::<u16>()?;
    let server = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    server.set_nonblocking(true)?;
    println!("LISTEN {}", server.local_addr()?);
    io::stdout().flush()?;
    let deadline = Instant::now() + Duration::from_secs(120);
    for expected in [DOWN, UP, DOWN | UP] {
        let mut stream = loop {
            match server.accept() {
                Ok((stream, _)) => break stream,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(10))
                }
                Err(e) => return Err(e.into()),
            }
        };
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        let sample = std::array::from_fn(|idx| idx as u8);
        let mut session = audio::negotiate(&mut stream, &sample, DOWN | UP)?;
        if session.accepted != expected {
            return Err("unexpected session mode".into());
        }
        session.down.send(
            &mut stream,
            if expected & DOWN != 0 {
                &[0; STEREO]
            } else {
                &[]
            },
        )?;
        let up = session.up.receive(&mut stream)?;
        let size = if expected & UP != 0 { MONO } else { 0 };
        if up != vec![0; size] {
            return Err("invalid synthetic audio response".into());
        }
        println!("PSA1 mode {expected} OK");
    }
    Ok(())
}
