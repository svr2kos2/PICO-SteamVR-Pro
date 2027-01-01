use super::*;

const OLD: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20));
const NEW: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 21));
const ID: ResumeId = ResumeId([42; 16]);
const RETAINED: Peer = Peer {
    ip: OLD,
    resume: Some(ID),
};

fn optics() -> Optics {
    Optics([-0.032, 0.032].map(|x| [-1., 1., 1., -1., x, 0., 0., 0., 0., 0., 1.]))
}

// Loopback traffic, with the source address supplied exactly where serve
// passes it to Pending. No real adapter changes or SteamVR launches.
fn pair(ip: IpAddr) -> io::Result<(TcpStream, Pending)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let client = TcpStream::connect(listener.local_addr()?)?;
    client.set_read_timeout(Some(Duration::from_secs(2)))?;
    client.set_nodelay(true)?;
    Ok((client, Pending::new(listener.accept()?.0, ip)?))
}

#[test]
fn status_keeps_the_listener_port_and_drops_the_peer_port_on_standby() {
    let shared = Shared::default();
    shared.update(|s| s.listen_port = Some(PORT));
    shared.connected(
        OLD,
        Some(51001),
        Video::default(),
        optics(),
        Capabilities::default(),
        None,
    );
    let ports = || {
        let s = shared.snapshot.lock().unwrap();
        (s.listen_port, s.peer_port)
    };
    assert_eq!(ports(), (Some(PORT), Some(51001)));
    shared.reconnecting(Video::default());
    assert_eq!(ports(), (Some(PORT), None));
    shared.listening(None);
    assert_eq!(ports(), (Some(PORT), None));
}

fn drive(
    pending: &mut Pending,
    previous: Option<Peer>,
    done: impl Fn(&Pending) -> bool,
) -> io::Result<Option<Negotiated>> {
    let audio = audio_live::Control::default();
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        let result = pending.advance(
            Video::default(),
            previous.map(|p| (p, optics())),
            &audio,
            Some(true),
            false,
        )?;
        if result.is_some() || done(pending) {
            return Ok(result);
        }
        assert!(Instant::now() < end, "stalled at {:?}", pending.step);
        thread::yield_now();
    }
}

fn manual(
    client: &mut TcpStream,
    pending: &mut Pending,
    previous: Option<Peer>,
) -> io::Result<ResumeId> {
    client.write_all(b"NEW1")?;
    assert!(
        drive(pending, previous, |p| matches!(
            p.greeting,
            Greeting::Manual(_)
        ))?
        .is_none()
    );
    let mut tag = [0; 4];
    client.read_exact(&mut tag)?;
    assert_eq!(&tag, b"RSM1");
    let mut id = [0; 16];
    client.read_exact(&mut id)?;
    assert!(id != [0; 16]);
    Ok(ResumeId(id))
}

fn complete(
    client: &mut TcpStream,
    pending: &mut Pending,
    previous: Option<Peer>,
) -> io::Result<Peer> {
    client.write_all(b"PSPH")?;
    optics().write(client)?;
    Pose {
        id: 1,
        sample_ns: 900,
        values: [0., 1.6, 0., 0., 0., 0., 1., 0.064],
    }
    .write(client)?;
    assert!(
        drive(pending, previous, |p| matches!(p.step, Step::Tracking(..))
            && p.used == 52)?
        .is_none()
    );
    assert_eq!(
        psvrp_protocol::VideoLayout::read_offer(client)?,
        (Video::default().layout()?, true)
    );
    let mut offer = [0; 48];
    client.read_exact(&mut offer)?;
    assert_eq!(&offer[..4], b"AUD1");
    assert_eq!(&offer[40..], b"XAS1\0\0\0\x01");
    assert_eq!(Optics::read(client)?, optics());
    Gaze::MISSING.write(client)?;
    let peer = drive(pending, previous, |_| false)?.unwrap().peer;
    if let Some(id) = peer.resume {
        assert!(!offer[8..40].windows(16).any(|bytes| bytes == id.0));
    }
    Ok(peer)
}

#[test]
fn switchable_anchors_preserve_preview_and_capabilities_across_wake() -> io::Result<()> {
    for prefix in [
        b"PSPQ", b"PSPR", b"PSPS", b"PSPT", b"PSPU", b"PSPV", b"PSPW", b"PSPX", b"PSPY", b"PSPZ",
        b"PSQ1", b"PSR1", b"PSS1",
    ] {
        for policy in [None, Some(false), Some(true)] {
            for resume in [false, true] {
                let (mut client, mut pending) = pair(OLD)?;
                if resume {
                    client.write_all(b"RSM1")?;
                    client.write_all(&ID.0)?;
                } else {
                    manual(&mut client, &mut pending, None)?;
                }
                client.write_all(prefix)?;
                let end = Instant::now() + Duration::from_secs(2);
                while !matches!(pending.step, Step::Projection(_)) {
                    pending.advance(
                        Video::default(),
                        resume.then_some((RETAINED, optics())),
                        &audio_live::Control::default(),
                        policy,
                        resume,
                    )?;
                    assert!(Instant::now() < end);
                    thread::yield_now();
                }
                if resume {
                    let mut tag = [0; 4];
                    client.read_exact(&mut tag)?;
                    assert_eq!(&tag, b"OKR1");
                }
                let mut offer = [0; 88];
                client.read_exact(&mut offer)?;
                assert_eq!(&offer[80..87], b"XAS1\0\0\0");
                assert_eq!(
                    offer[87],
                    match policy {
                        None => 0,
                        Some(false) => 2,
                        Some(true) => 1,
                    }
                );
                let caps = pending.caps;
                assert!(caps.hands && caps.controls);
                let face = matches!(
                    prefix,
                    b"PSPU"
                        | b"PSPV"
                        | b"PSPW"
                        | b"PSPX"
                        | b"PSPY"
                        | b"PSPZ"
                        | b"PSQ1"
                        | b"PSR1"
                        | b"PSS1"
                );
                assert_eq!(caps.av1, matches!(prefix, b"PSQ1" | b"PSR1" | b"PSS1"));
                assert_eq!(caps.ten_bit, matches!(prefix, b"PSR1" | b"PSS1"));
                assert_eq!(caps.expanded_planar, prefix == b"PSS1");
                assert_eq!(
                    caps.telemetry,
                    matches!(prefix, b"PSPY" | b"PSPZ" | b"PSQ1" | b"PSR1" | b"PSS1")
                );
                assert_eq!(
                    caps.floor,
                    matches!(
                        prefix,
                        b"PSPW" | b"PSPX" | b"PSPY" | b"PSPZ" | b"PSQ1" | b"PSR1" | b"PSS1"
                    )
                );
                if face {
                    let mut extra = [0; 8];
                    client.read_exact(&mut extra)?;
                    assert_eq!(&extra[..7], b"XFS1\0\0\0");
                    assert_eq!(extra[7], u8::from(resume));
                }
                assert_eq!(caps.face, face.then_some(resume));
                assert_eq!(
                    caps.hevc,
                    matches!(
                        prefix,
                        b"PSPR"
                            | b"PSPT"
                            | b"PSPV"
                            | b"PSPX"
                            | b"PSPZ"
                            | b"PSQ1"
                            | b"PSR1"
                            | b"PSS1"
                    )
                );
                assert_eq!(
                    caps.extended,
                    matches!(
                        prefix,
                        b"PSPS"
                            | b"PSPT"
                            | b"PSPU"
                            | b"PSPV"
                            | b"PSPW"
                            | b"PSPX"
                            | b"PSPY"
                            | b"PSPZ"
                            | b"PSQ1"
                            | b"PSR1"
                            | b"PSS1"
                    )
                );
                assert_eq!(caps.dial, caps.extended);
                assert_eq!(caps.anchors, policy.is_some());
                assert_eq!(caps.anchor_preview, policy.is_some());
                assert_eq!(caps.multi, policy.is_some());
                let shared = Shared::default();
                shared.preferences().private_steamvr = policy.is_some();
                let launched = shared.connected(OLD, None, Video::default(), optics(), caps, None);
                assert_eq!(launched.private_steamvr, policy.is_none());
                assert_eq!(shared.preferences().private_steamvr, policy.is_some());
                assert_eq!(
                    caps.spatial,
                    policy.map_or(alignment::Policy::Unavailable, alignment::Policy::Live)
                );
            }
        }
    }
    Ok(())
}

#[test]
fn anchor_preview_requires_new_version_resume_and_enabled_policy() -> io::Result<()> {
    for prefix in [
        b"PSPG", b"PSPH", b"PSPK", b"PSPL", b"PSPM", b"PSPN", b"PSPO", b"PSPP",
    ] {
        for policy in [true, false] {
            for resume in [true, false] {
                let (mut client, mut pending) = pair(OLD)?;
                let previous = resume.then_some((RETAINED, optics()));
                if resume {
                    client.write_all(b"RSM1")?;
                    client.write_all(&ID.0)?;
                } else {
                    manual(&mut client, &mut pending, None)?;
                }
                client.write_all(prefix)?;
                let end = Instant::now() + Duration::from_secs(2);
                while !matches!(pending.step, Step::Projection(_)) {
                    pending.advance(
                        Video::default(),
                        previous,
                        &audio_live::Control::default(),
                        Some(policy),
                        false,
                    )?;
                    assert!(Instant::now() < end);
                    thread::yield_now();
                }
                if resume {
                    let mut tag = [0; 4];
                    client.read_exact(&mut tag)?;
                    assert_eq!(&tag, b"OKR1");
                }
                let mut offer = [0; 88];
                client.read_exact(&mut offer)?;
                assert_eq!(&offer[80..87], b"XAS1\0\0\0");
                assert_eq!(offer[87], u8::from(policy));
                assert_eq!(pending.caps.spatial.available(), policy);
                assert_eq!(
                    pending.caps.anchor_preview,
                    policy && matches!(prefix, b"PSPM" | b"PSPN" | b"PSPO" | b"PSPP")
                );
            }
        }
    }
    Ok(())
}

fn initial_headset_report() -> [u8; 72] {
    let mut snapshot = [0; 72];
    snapshot[..4].copy_from_slice(b"XHI2");
    snapshot[11] = 1;
    snapshot[15] = 1;
    snapshot[50] = 0x80;
    snapshot[54] = 0x10; // Extended CTL1 arm support, no status bits set yet.
    snapshot[56..].fill(7);
    snapshot
}

#[test]
fn face_follows_optional_hands_and_preserves_framing_after_invalid_flags() -> io::Result<()> {
    check_face_framing(b"PSPV", false)?;
    check_face_framing(b"PSPW", true)?;
    check_face_framing(b"PSPX", true)
}

fn check_face_framing(prefix: &[u8; 4], floor: bool) -> io::Result<()> {
    let (mut client, mut pending) = pair(OLD)?;
    manual(&mut client, &mut pending, None)?;
    client.write_all(prefix)?;
    let mut request = Vec::new();
    optics().write(&mut request)?;
    request[..4].copy_from_slice(b"XRH1");
    client.write_all(&request)?;
    let mut pose = Pose {
        id: 1,
        sample_ns: 1_000_000_001,
        values: [0., 1.6, 0., 0., 0., 0., 1., 0.064],
    };
    pose.write(&mut client)?;
    Gaze::MISSING.write(&mut client)?;
    client.write_all(&initial_headset_report())?;
    let floor_packet = b"XFL1\0\0\0\x01\0\0\0\x02\x3e\0\0\0";
    if floor {
        client.write_all(floor_packet)?;
    }
    let hello = drive(&mut pending, None, |_| false)?.unwrap();
    assert_eq!(hello.first.pose, pose);
    assert_eq!(pending.caps.floor, floor);
    if floor {
        assert!(
            matches!(HeadsetPacket::read(&mut pending.socket)?, HeadsetPacket::Floor(s) if s.y == 0.125)
        );
    }
    assert!(pending.caps.hands && pending.caps.extended);
    assert_eq!(pending.caps.face, Some(false));
    let _ = psvrp_protocol::VideoLayout::read_offer(&mut client)?;
    let mut offer = [0; 56];
    client.read_exact(&mut offer)?;
    assert_eq!(&offer[48..], &face::request(false));
    assert_eq!(Optics::read(&mut client)?, optics());
    pending.socket.write_all(&face::request(true))?;
    let mut hot = [0; 8];
    client.read_exact(&mut hot)?;
    assert_eq!(&hot, b"XFS1\0\0\0\x01");

    for flags in [15_u32, 128, 15] {
        pose.id += 1;
        pose.sample_ns += 1;
        pose.write(&mut client)?;
        Gaze::MISSING.write(&mut client)?;
        if pose.id == 2 {
            Hands {
                pose_id: pose.id,
                sample_ns: pose.sample_ns,
                ..Hands::default()
            }
            .write(&mut client)?;
        }
        // Same VIEW angles and BD weights as the Android live-stream test.
        client.write_all(b"XFC2")?;
        client.write_all(&flags.to_be_bytes())?;
        client.write_all(&pose.sample_ns.to_be_bytes())?;
        client.write_all(&(-17_f32).to_be_bytes())?;
        client.write_all(&28_f32.to_be_bytes())?;
        for i in 2..54 {
            client.write_all(&(i as f32 / 54.).to_be_bytes())?;
        }
        if floor {
            client.write_all(floor_packet)?;
        }
        client.write_all(b"RDY1\0\0\x06\xc0")?;

        let mut read = || HeadsetPacket::read(&mut pending.socket);
        assert!(matches!(read()?, HeadsetPacket::Sample(s) if s.pose == pose));
        if pose.id == 2 {
            assert!(matches!(read()?, HeadsetPacket::Hands(h) if h.pose_id == pose.id));
        }
        let HeadsetPacket::Face(frame) = read()? else {
            panic!("missing face packet");
        };
        if flags == 128 {
            assert!(frame.is_none());
        } else {
            let f = frame.unwrap();
            assert_eq!(f.ns, pose.sample_ns);
            assert_eq!((f.pitch, f.yaw), (-17., 28.));
            assert_eq!(f.weights[51], 53. / 54.);
        }
        if floor {
            assert!(
                matches!(read()?, HeadsetPacket::Floor(s) if s.generation == 1 && s.source == 2)
            );
        }
        assert!(matches!(read()?, HeadsetPacket::Ready(1728)));
    }
    Ok(())
}

#[test]
fn extended_admission_needs_tracking_and_the_entire_initial_apk_report() -> io::Result<()> {
    let (mut client, mut pending) = pair(OLD)?;
    client.write_all(b"PSPK")?;
    optics().write(&mut client)?;
    Pose {
        id: 1,
        sample_ns: 900,
        values: [0., 1.6, 0., 0., 0., 0., 1., 0.064],
    }
    .write(&mut client)?;
    Gaze::MISSING.write(&mut client)?;
    let snapshot = initial_headset_report();
    client.write_all(&snapshot[..71])?;
    assert!(
        drive(&mut pending, None, |p| matches!(p.step, Step::Headset(..))
            && p.used == 71)?
        .is_none()
    );
    assert!(pending.headset.is_none());
    client.write_all(&snapshot[71..])?;
    client.write_all(b"RDY1\0\0\x06\xc0")?;
    let result = drive(&mut pending, None, |_| false)?.unwrap();
    assert_eq!(result.first.pose.id, 1);
    let link = pending.headset.as_ref().unwrap();
    let target = link.target(Some(true), Instant::now()).unwrap();
    // No reported arm values yet. The first heartbeat is not a mismatch.
    assert_eq!(target.missing, crate::adb::ACCESSIBILITY);
    assert_eq!((target.can_open_by_app, target.mask_enabled), (None, None));
    assert!(matches!(
        HeadsetPacket::read(&mut pending.socket)?,
        HeadsetPacket::Ready(1728)
    ));
    Ok(())
}

#[test]
fn automatic_resume_tracks_a_new_address_only_after_complete_tracking() -> io::Result<()> {
    let (mut client, mut pending) = pair(OLD)?;
    let id = manual(&mut client, &mut pending, None)?;
    let retained = complete(&mut client, &mut pending, None)?;
    assert_eq!(retained.ip, OLD);
    assert!(retained.resume == Some(id));

    let (mut client, mut pending) = pair(NEW)?;
    let deadline = pending.deadline;
    client.write_all(b"RSM1")?;
    client.write_all(&id.0[..5])?;
    assert!(
        drive(&mut pending, Some(retained), |p| matches!(
            p.step,
            Step::ResumeId
        ) && p.used == 5)?
        .is_none()
    );
    client.write_all(&id.0[5..])?;
    assert!(
        drive(&mut pending, Some(retained), |p| matches!(
            p.greeting,
            Greeting::Automatic(_)
        ))?
        .is_none()
    );
    let mut tag = [0; 4];
    client.read_exact(&mut tag)?;
    assert_eq!(&tag, b"OKR1");
    assert_eq!(pending.deadline, deadline);
    let resumed = complete(&mut client, &mut pending, Some(retained))?;
    assert_eq!(resumed.ip, NEW);
    assert!(resumed.resume == Some(id));
    Ok(())
}

#[test]
fn manual_rejoin_rotates_id_and_legacy_rejoin_clears_it() -> io::Result<()> {
    let (mut client, mut pending) = pair(OLD)?;
    let id = manual(&mut client, &mut pending, Some(RETAINED))?;
    assert!(id != ID);
    let next = complete(&mut client, &mut pending, Some(RETAINED))?;
    assert!(next.resume == Some(id));
    let (mut client, mut pending) = pair(OLD)?;
    let legacy = complete(&mut client, &mut pending, Some(next))?;
    assert!(legacy.resume.is_none());
    Ok(())
}

#[test]
fn wrong_or_missing_session_and_manual_ip_change_receive_end_before_video() -> io::Result<()> {
    for (ip, previous, tag, id) in [
        (OLD, None, b"RSM1", Some(ID)),
        (OLD, Some(RETAINED), b"RSM1", Some(ResumeId([0; 16]))),
        (NEW, Some(RETAINED), b"RSM1", Some(ResumeId([1; 16]))),
        (
            OLD,
            Some(Peer {
                ip: OLD,
                resume: None,
            }),
            b"RSM1",
            Some(ID),
        ),
        (NEW, Some(RETAINED), b"NEW1", None),
        (NEW, Some(RETAINED), b"PSPH", None),
    ] {
        let (mut client, mut pending) = pair(ip)?;
        client.write_all(tag)?;
        if let Some(id) = id {
            client.write_all(&id.0)?;
        }
        let err = drive(&mut pending, previous, |_| false).err().unwrap();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        let mut reply = [0; 4];
        client.read_exact(&mut reply)?;
        assert_eq!(&reply, b"END1");
        assert!(pending.audio.is_none());
    }
    Ok(())
}

#[test]
fn abandoned_prefixes_cannot_extend_deadline_or_start_a_new_session() -> io::Result<()> {
    let (mut client, mut pending) = pair(OLD)?;
    client.write_all(b"RSM1")?;
    client.shutdown(Shutdown::Write)?;
    let err = drive(&mut pending, Some(RETAINED), |_| false)
        .err()
        .unwrap();
    assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);

    let (mut client, mut pending) = pair(OLD)?;
    let deadline = pending.deadline;
    manual(&mut client, &mut pending, Some(RETAINED))?;
    assert_eq!(pending.deadline, deadline);
    pending.deadline = Instant::now();
    let err = drive(&mut pending, Some(RETAINED), |_| false)
        .err()
        .unwrap();
    assert_eq!(err.kind(), io::ErrorKind::TimedOut);

    let (mut client, mut pending) = pair(NEW)?;
    client.write_all(b"RSM1")?;
    client.write_all(&ID.0)?;
    assert!(
        drive(&mut pending, Some(RETAINED), |p| matches!(
            p.greeting,
            Greeting::Automatic(_)
        ))?
        .is_none()
    );
    client.write_all(b"PSPH")?;
    let err = drive(&mut pending, None, |_| false).err().unwrap();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    let mut reply = [0; 8];
    client.read_exact(&mut reply)?;
    assert_eq!(&reply, b"OKR1END1");
    Ok(())
}
