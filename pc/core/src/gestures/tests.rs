use super::*;

const EXAMPLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/example.wasm"));

fn pose() -> Pose {
    Pose {
        id: 18,
        sample_ns: 1_000_000_000,
        values: [0., 1.6, 0., 0., 0., 0., 1., 0.064],
    }
}
fn sample(ms: u64, middle: f32, ring: f32) -> Hands {
    let mut sample = Hands {
        pose_id: pose().id,
        sample_ns: pose().sample_ns + ms * 1_000_000,
        ..Hands::default()
    };
    let h = &mut sample.hands[1];
    h.valid = 0x03ff_ffff;
    for j in &mut h.joints {
        j[6] = 1.;
    }
    h.joints[10][0] = 0.065;
    h.joints[15][0] = middle;
    h.joints[20][0] = ring;
    h.joints[12][1] = 0.08;
    sample
}

fn targets<const N: usize>(a: [&str; N]) -> Vec<String> {
    a.map(String::from).to_vec()
}

#[test]
fn wasm_middle_pinch_arms_releases_and_rebinds() {
    for device in ["steamvr.hmd", "steamvr.right", "psvrp.mic_mute"] {
        let mut config = defaults();
        config[1].bindings.insert("pinch".into(), targets([device]));
        let mut p = Pipeline::compile(&config).unwrap();
        let lock = p
            .graph
            .sources
            .iter()
            .position(|s| s.component.name == "psvrp_scroll_lock");
        let stick = p
            .graph
            .sources
            .iter()
            .position(|s| s.component.name == "psvrp_move")
            .unwrap();
        assert_eq!(p.graph.sources[stick].component.kind, Kind::Joystick as u32);
        if let Some(i) = lock {
            assert_eq!(
                p.graph.sources[i].component.flags,
                if device == "steamvr.right" { 2 } else { 0 }
            )
        }
        for (ms, gap, on) in [
            (0, 0.01, false),
            (10, 0.05, false),
            (44, 0.05, false),
            (55, 0.012, true),
            (66, 0.025, true),
            (77, 0.045, false),
            (200, 0.01, false),
        ] {
            let frame = p.recognize(&sample(ms, gap, 0.05), &pose());
            assert_eq!(frame.signals[stick].active, on);
            assert_eq!(frame.signals[stick].values, [0.; 7]);
            assert_eq!(
                lock.map_or(frame.controls[4].is_some(), |i| frame.signals[i].active),
                on
            );
        }
    }
}

#[test]
fn middle_stick_holds_position_and_releases_both_axes() {
    let mut p = Pipeline::compile(&defaults()).unwrap();
    let slot = p
        .graph
        .sources
        .iter()
        .position(|s| s.component.name == "psvrp_move")
        .unwrap();
    let mut read = |ms, xyz: [f32; 3], gap| {
        let mut hands = sample(ms, gap, 0.05);
        hands.hands[1].joints[0][..3].copy_from_slice(&xyz);
        p.recognize(&hands, &pose()).signals[slot]
    };
    read(0, [0.; 3], 0.06);
    read(35, [0.; 3], 0.06);
    assert!(read(50, [0.; 3], 0.01).active);
    let diagonal = read(60, [0.035, -0.015, -0.020], 0.01);
    assert!(diagonal.active && diagonal.values[0] > 0.3);
    assert!((diagonal.values[0] - diagonal.values[1]).abs() < 0.001);
    assert_eq!(
        read(100, [0.035, -0.015, -0.020], 0.01).values,
        diagonal.values
    );
    let released = read(110, [0.035, -0.015, -0.020], 0.06);
    assert!(!released.active);
    assert_eq!(released.values, [0.; 7]);
}

#[test]
fn migrate_old_pad_links_without_resetting_devices_or_new_joystick_links() {
    let mut items = defaults();
    let previous = targets(["steamvr.left", "module:old.pad:input"]);
    items[1]
        .bindings
        .insert("movement".into(), previous.clone());
    items[0].enabled = false;
    for old in [json!(items), json!({"version":2,"modules":items})] {
        let entries = decode(old).unwrap();
        assert_eq!(entries[1].bindings["movement"], targets(["steamvr.left"]));
        assert!(!entries[0].enabled);
        assert!(Pipeline::compile(&entries).is_ok());
    }
    let current = decode(json!({"version":3,"modules":items})).unwrap();
    assert_eq!(current[1].bindings["movement"], previous);
}

#[test]
fn imports_are_copied_unbound_and_transactional() {
    let dir = std::env::temp_dir().join(format!(
        "psvrp-gesture-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("gestures-v1.json");
    let file = dir.join("demo.wasm");
    let mut lib = Library::load(path.clone());
    assert!(lib.error.is_none());
    assert_eq!(
        lib.status()["modules"][0]["outputs"][0]["targets"],
        json!(["steamvr.left"])
    );
    fs::write(&file, b"bad").unwrap();
    assert!(lib.import(&file).is_err() && !path.exists());
    fs::write(&file, EXAMPLE).unwrap();
    lib.import(&file).unwrap();
    assert!(lib.import(&file).is_err());
    fs::remove_file(&file).unwrap();
    let imported = &lib.status()["modules"][3];
    assert_eq!(imported["enabled"], false);
    assert_eq!(imported["outputs"][0]["targets"], json!([]));
    assert!(lib.remove("psvrp.swipes").is_err());
    assert!(
        lib.bind("demo.tilt", "tilt".into(), targets(["psvrp.mic_mute"]))
            .is_err()
    );
    assert!(
        lib.bind("psvrp.middle", "unknown".into(), targets(["steamvr.hmd"]))
            .is_err()
    );
    lib.bind("demo.tilt", "tilt".into(), targets(["steamvr.right"]))
        .unwrap();
    lib.enable("demo.tilt", true).unwrap();
    let mut restored = Library::load(path.clone());
    assert_eq!(lib.status(), restored.status());
    {
        let mut p = restored.pipeline.lock().unwrap();
        let axis = p.graph.sources.len() - 1;
        assert!(!p.recognize(&sample(0, 0.06, 0.05), &pose()).signals[axis].active);
        assert_eq!(
            p.recognize(&sample(22, 0.06, 0.01), &pose()).signals[axis].values[1],
            1.
        );
        assert!(!p.recognize(&Hands::default(), &pose()).signals[axis].active);
        assert!(!p.recognize(&sample(33, 0.06, 0.01), &pose()).signals[axis].active);
    }
    restored.reset().unwrap();
    assert_eq!(restored.status()["modules"][3]["enabled"], false);
    restored.remove("demo.tilt").unwrap();
    assert_eq!(
        Library::load(path.clone()).status()["modules"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn module_failure_disables_only_its_own_outputs() {
    let mut p = Pipeline::compile(&defaults()).unwrap();
    assert!(Processor::load(&[0; wasm::MAX_FILE + 1]).is_err());
    assert!(Processor::load(&EXAMPLE[..40]).is_err());
    // Force a bounds failure while handing the first guest its next frame.
    p.loaded[0]
        .processor
        .as_mut()
        .unwrap()
        .invalidate_frame_for_test();
    p.recognize(&sample(0, 0.06, 0.05), &pose());
    assert!(p.loaded[0].error.is_some());
    assert!(p.loaded[0].processor.is_none());
    p.recognize(&sample(33, 0.06, 0.05), &pose());
    assert!(p.recognize(&sample(44, 0.01, 0.05), &pose()).signals[3].active);
}

const RELAY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/relay.wasm"));

#[test]
fn typed_fanout_relay_cycle_and_hot_switch() {
    let mut config = defaults();
    let mut before = Pipeline::compile(&config).unwrap();
    before.graph.attach(Some(before.graph.sources.clone()));
    let relay = "module:demo.relay:hold";
    config[1].bindings.insert(
        "pinch".into(),
        targets(["steamvr.right", relay, "psvrp.passthrough_toggle"]),
    );
    config.push(Entry {
        id: "demo.relay".into(),
        enabled: true,
        wasm: Some(STANDARD.encode(RELAY)),
        bindings: BTreeMap::from([
            ("active".into(), targets(["psvrp.mic_mute"])),
            ("palm".into(), targets(["steamvr.right"])),
        ]),
    });
    let mut p = Pipeline::compile(&config).unwrap();
    let run = |p: &mut Pipeline| {
        p.recognize(&sample(0, 0.06, 0.05), &pose());
        p.recognize(&sample(33, 0.06, 0.05), &pose());
        p.recognize(&sample(44, 0.01, 0.05), &pose())
    };
    let f = run(&mut p);
    assert!(f.signals[3].active && f.signals[6].active);
    assert_eq!(f.signals[6].values[6], 1.);
    assert_eq!(f.controls, [Some(1.), None, None, None, Some(1.)]);
    p.graph.attach(before.graph.session.clone());
    assert!(p.graph.restart());
    let f = run(&mut p);
    assert!(f.signals[3].active && !f.signals[6].active);
    assert_eq!(f.controls[4], Some(1.));
    config[2].bindings.insert("pinch".into(), targets([relay]));
    assert!(Pipeline::compile(&config).is_err());
    config[1].bindings.clear();
    config[2].bindings.clear();
    config[3].bindings.insert("active".into(), targets([relay]));
    assert!(Pipeline::compile(&config).is_err());
    config[3].bindings.remove("active");
    config[1]
        .bindings
        .insert("movement".into(), targets([relay]));
    assert!(Pipeline::compile(&config).is_err());
    config[1]
        .bindings
        .insert("movement".into(), targets(["steamvr.left", "steamvr.left"]));
    assert!(Pipeline::compile(&config).is_err());
}

#[test]
fn control_packets_are_opt_in_edge_triggered_and_coalesced() {
    let mut c = routing::Controls::default();
    c.update([None; 5], [false; 6]);
    assert!(c.take().is_none());
    let a = [Some(1.), Some(0.5), Some(0.6), Some(0.75), Some(1.)];
    c.update(a, [false; 6]);
    c.update(a, [false; 6]);
    let packet = c.take().unwrap();
    assert_eq!(&packet[..8], b"CTL1\x1f\0\0\0");
    for (b, val) in packet[8..].as_chunks::<4>().0.iter().zip(a) {
        assert_eq!(*b, val.unwrap().to_le_bytes())
    }
    c.update(a, [false; 6]);
    assert!(c.take().is_none());
    c.update([None; 5], [false; 6]);
    c.update([Some(1.), None, None, None, Some(1.)], [false; 6]);
    let packet = c.take().unwrap();
    assert_eq!(packet[4], 17);
    assert_eq!(&packet[8..12], &[0; 4]);
    assert_eq!(&packet[24..], &[0; 4]);
}

#[test]
fn wake_preserves_audio_choices_without_replaying_gestures() {
    let mut c = routing::Controls::default();
    c.update([None; 5], [false; 6]);
    c.update([Some(1.), None, Some(0.5), None, Some(1.)], [false; 6]);
    c.suspend();
    let toggle = [None, None, None, None, Some(1.)];
    c.update(toggle, [false; 6]);
    assert!(c.take().is_none());
    c.update([None; 5], [false; 6]);
    c.update(toggle, [false, false, true, false, false, false]);
    let packet = c.take().unwrap();
    assert_eq!(packet[4], 0x14);
    assert_eq!(packet[16..20], 0.6_f32.to_le_bytes());
    assert_eq!(packet[24..], 0_f32.to_le_bytes());
}

#[test]
fn migrate_defaults_without_assigning_custom_actions() {
    let items = decode(json!([
        {"id":"psvrp.swipes","enabled":true,"bindings":{"up":"none","down":"dashboard_open"}},
        {"id":"psvrp.middle","enabled":false,"bindings":{"pinch":"scroll_hold"}}
    ]))
    .unwrap();
    assert!(items[0].bindings["up"].is_empty());
    assert_eq!(items[1].bindings["movement"], targets(["steamvr.right"]));
    assert!(!items[1].enabled);
    assert!(Pipeline::compile(&items).is_ok());
}

#[test]
fn button_adjustments_require_release_and_cancel_opposites() {
    let mut c = routing::Controls::default();
    c.update([None; 5], [false; 6]);
    let step = [true, true, false, true, false, false];
    c.update([None; 5], step);
    let b = c.take().unwrap();
    assert_eq!(b[4], 4);
    assert_eq!(b[16..20], 0.9_f32.to_le_bytes());
    c.update([None; 5], step);
    assert!(c.take().is_none());
}

#[test]
fn right_pointer_migrates_only_old_single_target_defaults() {
    let mut preview = defaults();
    preview[1]
        .bindings
        .insert("pinch".into(), targets(["steamvr.hmd"]));
    preview[1].bindings.insert("movement".into(), Vec::new());
    preview[2].bindings.insert(
        "pinch".into(),
        targets(["steamvr.hmd", "psvrp.volume_down"]),
    );
    let entries = decode(json!(preview)).unwrap();
    assert_eq!(entries[1].bindings["pinch"], targets(["steamvr.right"]));
    assert!(entries[1].bindings["movement"].is_empty());
    assert_eq!(entries[2].bindings["pinch"], preview[2].bindings["pinch"]);
    let custom = decode(json!({"version":2,"modules":preview})).unwrap();
    assert_eq!(custom[1].bindings["pinch"], targets(["steamvr.hmd"]));
    let graph = Pipeline::compile(&defaults()).unwrap().graph;
    let buttons = graph
        .sources
        .iter()
        .filter(|s| s.component.flags != 0)
        .map(|s| (s.component.device, s.component.flags))
        .collect::<Vec<_>>();
    assert_eq!(buttons, [(2, 2), (2, 1)]);
    assert!(graph.sources.iter().all(|s| s.component.device != 0));
}
