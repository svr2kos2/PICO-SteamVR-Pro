//! Run via native/test.ps1. Exercises the real mapping with a separate native process.
#[cfg(all(windows, target_arch = "x86_64"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use psvrp_channel::{AUX_BYTES, Config, Host};
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
        time::{Duration, Instant},
    };

    const ID: u64 = 0x12345678abcdef01;
    let name = format!(r"Local\PSVRP_Pro_Interop_{}", std::process::id());
    let mut host = Host::create(
        &name,
        Config {
            mbps: 120,
            aadt_codec: psvrp_protocol::Codec::Hevc,
            tan_half: 1.25,
            ..Config::default()
        },
    )?;
    let eyes = [-0.032, 0.032].map(|x| [-1., 1., 1., -1., x, 0., 0., 0., 0., 0., 1.]);
    host.set_optics(eyes)?;
    assert_eq!(host.applied_optics(), None);
    assert!(!host.frame_event_ready());
    assert!(!host.wait_frame_hint()); // producer not connected
    let mut pose = [1.0, -2.0, 3.0, 0.0, 0.0, 0.0, 1.0, 0.064];
    host.publish_pose(ID, pose)?;
    let mut child = Command::new(
        std::env::args_os()
            .nth(1)
            .ok_or("expected pvr1-probe path")?,
    )
    .args(["--interop", &name])
    .stdout(Stdio::piped())
    .spawn()?;
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line)?;
    assert_eq!(line.trim(), "ready");
    assert!(host.frame_event_ready());
    assert!(host.wait_frame_hint()); // signal before wait, no lost wakeup
    assert!(!host.wait_frame_hint()); // automatic reset, unread slot still valid
    let first = host.try_frame()?.ok_or("did not receive IDR")?;
    assert_eq!(host.applied_optics(), Some((child.id(), eyes)));
    assert!(first.keyframe && !first.live_depth);
    assert_eq!(first.seq, 2);
    assert_eq!(first.pose_id, ID);
    assert_eq!(first.pose, pose);
    assert_eq!(first.focus_ns, 0x123456789);
    assert_eq!(
        (first.left, first.right, first.focus_flags),
        ([2602; 2], [2377; 2], 0)
    );
    assert_eq!(first.encode_us, 900);
    assert_eq!(
        (first.published_qpc, first.copy_qpc, first.submit_qpc),
        (1001, 1002, 1003)
    );

    pose[1] = 2.0;
    host.publish_pose(ID + 1, pose)?;
    let start = Instant::now();
    let mut next = || -> Result<_, Box<dyn std::error::Error>> {
        loop {
            if host.wait_frame_hint() {
                break Ok(host.try_frame()?.ok_or("wake before slot release")?);
            }
            if start.elapsed() > Duration::from_secs(5) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("did not receive P frame".into());
            }
        }
    };
    let second = next()?;
    let opaque = next()?;
    let changed = next()?;
    if !child.wait()?.success() {
        return Err("producer failed".into());
    }
    assert!(!host.frame_event_ready());
    assert_eq!(second.seq, 4);
    assert_eq!((second.pose_id, second.pose), (ID + 1, pose));
    assert!(!second.keyframe && !second.live_depth);
    assert_eq!((second.left, second.right), ([2602; 2], [2602; 2]));
    assert_eq!(second.focus_flags, 0);
    // All frames remain independently readable even after the native process
    // has reused the slot and closed its view.
    assert_eq!(
        psvrp_protocol::legend::split_pair(&first.hevc)?.0.last(),
        Some(&0x91)
    );
    assert_eq!(
        psvrp_protocol::legend::split_pair(&second.hevc)?.1.last(),
        Some(&0x92)
    );
    assert_eq!(first.aux.len(), AUX_BYTES);
    assert_eq!(second.aux.len(), AUX_BYTES);
    assert!(first.aux.iter().all(|&x| x == 0x8a));
    assert!(second.aux.iter().all(|&x| x == 0x8b));
    assert_eq!((opaque.seq, changed.seq), (6, 8));
    assert!(matches!(opaque.aux, std::borrow::Cow::Borrowed(_)));
    assert_eq!(opaque.aux, psvrp_protocol::Frame::opaque_aux());
    assert_eq!(&changed.aux[AUX_BYTES - 2..], &[0x8b, 0x11]);
    assert!(host.try_frame()?.is_none());
    println!(
        "PVR1 OK: XRF1 + Rust pose -> C++ producer -> Rust owned HEVC + RG8; AUX1; frame events; ACK 2, 4, 6, 8"
    );
    Ok(())
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn main() {
    panic!("check_pvr1 requires x86_64 Windows");
}
