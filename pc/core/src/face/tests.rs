use super::*;

#[test]
fn face_fields_are_big_endian_and_invalid_areas_never_leak() {
    let mut payload = Vec::from((CAPTURE | LOWER | GAZE).to_be_bytes());
    payload.extend(123456789u64.to_be_bytes());
    payload.extend((-15.5f32).to_be_bytes());
    payload.extend(24.5f32.to_be_bytes());
    for i in 0..52 {
        let value = match i {
            19 => f32::NAN,
            20 => 2.,
            21 => -1.,
            _ => 0.25,
        };
        payload.extend(value.to_be_bytes());
    }
    let read = |data: &[u8]| Frame::read(&mut &data[..]).unwrap();
    let f = read(&payload).unwrap();
    assert_eq!(f.ns, 123456789);
    assert_eq!((f.pitch, f.yaw), (-15.5, 24.5));
    assert_eq!(f.weights[..22], [0.; 22]);
    assert_eq!(f.weights[22..], [0.25; 30]);
    assert!(Frame::read(&mut &payload[..227]).is_err());
    payload[12..16].copy_from_slice(&f32::INFINITY.to_be_bytes());
    let f = read(&payload).unwrap();
    assert_eq!(f.flags, CAPTURE | LOWER);
    assert_eq!(f.pitch, 0.);
    assert_eq!(f.yaw, 0.);
    for bad in [
        1,
        2,
        4,
        128,
        0xff,
        CAPTURE | 1 | PERMISSION,
        CAPTURE | 4 | UNFOCUSED,
    ] {
        payload[0..4].copy_from_slice(&bad.to_be_bytes());
        assert!(read(&payload).is_none());
    }
    payload[..4].fill(0);
    let off = read(&payload).unwrap();
    assert_eq!(off.weights, [0.; 52]);
    assert_eq!(request(false), *b"XFS1\0\0\0\0");
    assert_eq!(request(true), *b"XFS1\0\0\0\x01");
}

#[test]
fn local_angle_calibration_is_asymmetric_and_skips_invalid_gaze() {
    let conf = Settings {
        gain_up: 80,
        gain_down: 125,
        gain_x: 110,
        pitch_offset: 10,
        yaw_offset: -10,
        ..Settings::default()
    };
    let mut f = Frame {
        flags: GAZE,
        pitch: -10.,
        yaw: 20.,
        ..Frame::default()
    };
    let out = f.calibrated(conf);
    assert_eq!((out.pitch, out.yaw), (-7., 21.));
    f.pitch = 8.;
    assert_eq!(f.calibrated(conf).pitch, 11.);
    assert_eq!(Frame::default().calibrated(conf).yaw, 0.);
}

#[test]
fn pause_keeps_local_preview_but_disconnect_and_loss_clear_it() {
    let control = Arc::new(Control::default());
    assert_eq!(control.status().state, "off");
    let path = std::env::temp_dir().join(format!("psvrp-face-{}-test.json", std::process::id()));
    let settings = Settings {
        enabled: true,
        output: Output::Paused,
        ..Settings::default()
    };
    control.save(&path, settings).unwrap();
    assert!(
        control
            .save(
                &path,
                Settings {
                    gain_up: 301,
                    ..settings
                }
            )
            .is_err()
    );
    assert_eq!(Control::load(&path).status().settings, settings);
    assert_eq!(control.status().state, "disconnected");
    let mut f = Frame {
        flags: CAPTURE | DATA,
        yaw: 17.,
        ns: 5,
        ..Frame::default()
    };
    f.weights[50] = 0.5;
    {
        let _old = control.connect(false);
        control.submit(f);
        assert_eq!(control.status().state, "not_negotiated");
        assert_eq!(control.preview()["blob"], serde_json::json!([]));
    }
    let session = control.connect(true);
    let expect = |frame: Frame, state| {
        let until = Instant::now() + Duration::from_secs(2);
        while control.status().state != state {
            assert!(Instant::now() < until, "missing {state}");
            control.submit(frame);
            thread::sleep(Duration::from_millis(2));
        }
    };
    assert_eq!(control.status().state, "waiting");
    expect(f, "tracking");
    assert!(matches!(control.status().route, Route::None));
    assert_eq!(control.preview()["blob"][36], 127);
    assert_eq!(control.preview()["yaw"], 17.);
    assert!(
        !serde_json::to_value(control.status())
            .unwrap()
            .to_string()
            .contains("blob")
    );
    for (flag, state) in [
        (UNFOCUSED, "unfocused"),
        (PERMISSION, "permission"),
        (UNSUPPORTED, "unsupported"),
        (0, "lost"),
    ] {
        expect(
            Frame {
                flags: CAPTURE | flag,
                ..Frame::default()
            },
            state,
        );
        assert_eq!(control.preview()["blob"], serde_json::json!([]));
    }
    expect(f, "tracking");
    thread::sleep(TIMEOUT + Duration::from_millis(60));
    assert_eq!(control.status().state, "lost");
    assert_eq!(control.preview()["blob"], serde_json::json!([]));
    expect(f, "tracking");
    drop(session);
    assert_eq!(control.status().state, "disconnected");
    let _reconnect = control.connect(true);
    assert_eq!(control.status().state, "waiting");
    assert_eq!(control.preview()["blob"], serde_json::json!([]));
    expect(f, "tracking");
    control
        .save(
            &path,
            Settings {
                enabled: false,
                ..settings
            },
        )
        .unwrap();
    control.submit(f);
    assert_eq!(control.status().state, "off");
    assert_eq!(control.preview()["blob"], serde_json::json!([]));
    std::fs::remove_file(path).unwrap();
}
