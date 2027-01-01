use super::*;
use crate::face::{CAPTURE, DATA, mapping::Mapper};

#[test]
fn non_native_v2_uses_shapes_and_only_fills_missing_eyes() {
    let mut avatar = query::Avatar {
        port: 9000,
        id: "v2".into(),
        full: false,
        parameters: None,
        eye_active: Some(true),
        face_active: Some(false),
    };
    let root = "/avatar/parameters";
    let mut tree = serde_json::json!({"FULL_PATH":root, "CONTENTS":{
        "v2":{"FULL_PATH":format!("{root}/v2"),"CONTENTS":{}}
    }});
    for (name, channels) in [
        ("JawOpen", PARAMETERS | LOOK | LIDS),
        ("EyeLidLeft", PARAMETERS | LOOK),
        ("EyeLidRight", PARAMETERS | LOOK),
        ("EyeLeftX", PARAMETERS),
        ("EyeRightX", PARAMETERS),
        ("EyeY", PARAMETERS),
    ] {
        tree["CONTENTS"]["v2"]["CONTENTS"][name] = serde_json::json!({
            "FULL_PATH":format!("{root}/v2/{name}"), "TYPE":"f", "ACCESS":3
        });
        avatar.parameters = parameters::Bindings::discover(&tree);
        for toggle in [false, true] {
            let (dst, route) = vrchat(&avatar, CAPTURE | DATA, toggle);
            assert!(matches!(route, Route::Parameters));
            assert_eq!(dst.channels, channels, "{name}");
            let mut sender = Sender::default();
            sender.last = Some(dst);
            assert_eq!(
                sender.parameter_count(),
                tree["CONTENTS"]["v2"]["CONTENTS"]
                    .as_object()
                    .map(|v| v.len())
            );
            sender.last = None;
            assert_eq!(sender.parameter_count(), None);
        }
    }
}

#[test]
#[ignore = "requires VRChat with an active custom v2 avatar, read-only OSCQuery"]
fn discover_current_avatar_and_check_bundles_on_isolated_socket() -> io::Result<()> {
    let sink = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    sink.set_read_timeout(Some(Duration::from_secs(1)))?;
    let mut avatar = query::Discovery::default().poll().expect("VRChat OSCQuery");
    // Only the dynamic test port will ever be used to send these synthetic keys.
    avatar.port = sink.local_addr()?.port();
    let (dst, route) = vrchat(&avatar, CAPTURE | DATA, true);
    assert!(matches!(route, Route::Parameters));
    let controls = dst.parameters.as_ref().unwrap();
    let count = controls.count();
    assert!(count > 0);
    eprintln!(
        "v2 count={count} gaze={} lids={}",
        controls.gaze, controls.lids
    );
    let mut f = Frame {
        flags: CAPTURE | DATA,
        pitch: -15.,
        yaw: 17.5,
        ..Frame::default()
    };
    f.weights[50] = 1.;
    f.weights[5] = 1.;
    let blob = Mapper::default().map(&f, &Settings::default(), Duration::ZERO);
    let mut sender = Sender::default();
    assert!(matches!(
        sender.publish(dst, route, &f, &blob),
        Route::Parameters
    ));
    let collect = || -> io::Result<std::collections::BTreeMap<String, Vec<u8>>> {
        let mut seen = std::collections::BTreeMap::new();
        let mut buf = [0; 2048];
        let mut bundles = 0;
        while seen.len() < count {
            let n = sink.recv(&mut buf)?;
            assert!(n <= 1400);
            assert_eq!(&buf[..16], b"#bundle\0\0\0\0\0\0\0\0\x01");
            bundles += 1;
            let mut rest = &buf[16..n];
            while !rest.is_empty() {
                let len = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
                let msg = &rest[4..4 + len];
                let end = msg.iter().position(|&b| b == 0).unwrap();
                let path = std::str::from_utf8(&msg[..end]).unwrap();
                assert!(path.starts_with("/avatar/parameters/") && path.contains("/v2/"));
                assert!(
                    seen.insert(
                        path.to_owned(),
                        msg[(end + 1).next_multiple_of(4)..].to_vec()
                    )
                    .is_none()
                );
                rest = &rest[4 + len..];
            }
        }
        eprintln!(
            "validated {} parameters in {bundles} OSC bundles",
            seen.len()
        );
        Ok(seen)
    };
    let active = collect()?;
    sender.stop();
    let neutral = collect()?;
    for (key, on, off) in [
        ("JawOpen", 1_f32, 0_f32),
        ("EyeLidLeft", 0., 0.75),
        ("EyeLeftX", 127. / 255., 0.),
    ] {
        let path = format!("/avatar/parameters/v2/{key}");
        if let Some(msg) = active.get(&path) {
            assert_eq!(&msg[..4], b",f\0\0");
            assert_eq!(&msg[4..], &on.to_be_bytes());
            assert_eq!(&neutral[&path][4..], &off.to_be_bytes());
        }
    }
    Ok(())
}

#[test]
fn hot_switch_uses_same_look_weights_and_releases_only_retired_channels() -> io::Result<()> {
    let sink = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    sink.set_read_timeout(Some(Duration::from_millis(300)))?;
    let receive = || {
        let mut buf = [0; 1024];
        let n = sink.recv(&mut buf).unwrap();
        buf[..n].to_vec()
    };
    let mut avatar = query::Avatar {
        port: sink.local_addr()?.port(),
        id: "shapes".into(),
        full: true,
        parameters: None,
        face_active: Some(true),
        eye_active: Some(true),
    };
    let (tx, results) = mpsc::sync_channel(1);
    let (stop, _rx) = mpsc::channel();
    let mut sender = Sender {
        watch: Some(Watch {
            results,
            _until_drop: stop,
            avatar: None,
        }),
        udp: None,
        last: None,
        updates: Default::default(),
    };
    let mut conf = Settings {
        enabled: true,
        ..Settings::default()
    };
    let mut f = Frame {
        flags: CAPTURE | DATA,
        pitch: -15.,
        yaw: 17.5,
        ns: 123,
        ..Frame::default()
    };
    f.weights[5] = 1.;
    f.weights[50] = 0.5;
    let mut mapper = Mapper::default();
    let blob = mapper.map(&f, &conf, Duration::ZERO);
    assert_eq!(blob[..10], [127, 0, 127, 0, 0, 127, 127, 0, 0, 255]);
    assert_eq!(blob[36], 127);
    tx.send(Some(avatar.clone())).unwrap();
    assert!(matches!(
        sender.send(&f, &blob, conf),
        (Route::Native, Some(true), Some(true))
    ));
    assert_eq!(receive(), osc::face(&blob));
    assert_eq!(receive(), osc::gaze(-15., 17.5));
    conf.direct_gaze = false;
    assert_eq!(mapper.map(&f, &conf, Duration::from_millis(11)), blob);
    sender.send(&f, &blob, conf);
    assert_eq!(receive(), osc::gaze(0., 0.));
    assert_eq!(receive(), osc::face(&blob));
    sender.send(&f, &blob, conf);
    assert_eq!(receive(), osc::face(&blob));
    avatar.full = false;
    avatar.id = "eyes".into();
    tx.send(Some(avatar)).unwrap();
    assert!(matches!(sender.send(&f, &blob, conf).0, Route::Eyes));
    assert_eq!(receive(), osc::face(&[0; 102]));
    assert_eq!(receive(), osc::gaze(-15., 17.5));
    assert_eq!(receive(), osc::blink(0.5));
    tx.send(None).unwrap();
    assert!(matches!(sender.send(&f, &blob, conf).0, Route::Waiting));
    assert_eq!(receive(), osc::gaze(0., 0.));
    assert_eq!(receive(), osc::blink(0.));
    sender.stop();
    sink.set_nonblocking(true)?;
    assert_eq!(
        sink.recv(&mut [0; 1024]).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    Ok(())
}

#[test]
fn space_pro_packet_preserves_raw_weights_without_a_second_calibration() {
    let mut f = Frame {
        flags: CAPTURE | DATA,
        ns: 123456,
        pitch: -15.,
        yaw: 35.,
        ..Frame::default()
    };
    f.weights = std::array::from_fn(|i| (i + 1) as f32 / 52.);
    let wire = external(&f);
    assert_eq!(&wire[..8], &[0, 0, 2, 0, 0, 0, 1, 0]);
    assert_eq!(&wire[8..16], &f.ns.to_le_bytes());
    assert_eq!(&wire[16..24], &f.ns.to_le_bytes());
    let v = |i: usize| f32::from_le_bytes(wire[24 + i * 4..28 + i * 4].try_into().unwrap());
    assert_eq!([v(2), v(45), v(44), v(11)], [1., 1., 0., 0.]);
    assert_eq!([v(31), v(35), v(0), v(12)], [0.5, 0.5, 0., 0.]);
    assert_eq!(v(7), f.weights[50]);
    assert_eq!(v(19), f.weights[29]);
    assert_eq!(v(51), 1.);
    assert!(wire[232..].iter().all(|&b| b == 0));
    let mut indices = PICO_TO_XR;
    indices.sort();
    assert_eq!(indices, std::array::from_fn(|i| i));
}
