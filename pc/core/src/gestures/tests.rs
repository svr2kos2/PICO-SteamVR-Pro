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

fn slot(p: &Pipeline, name: &str) -> usize {
    p.graph
        .sources
        .iter()
        .position(|s| s.component.name == name)
        .unwrap()
}

fn both(ms: u64, index: f32, middle: f32) -> Hands {
    let mut h = sample(ms, middle, 0.05);
    h.hands[1].joints[10][0] = index;
    h.hands[0] = h.hands[1];
    h
}

#[test]
fn overview_separates_held_gestures_from_recent_pulses() {
    let library = Library::load(
        std::env::temp_dir().join(format!("psvrp-indicators-{}.json", std::process::id())),
    );
    let now = Instant::now();
    {
        let mut pipeline = library.pipeline.lock().unwrap();
        pipeline.last_at = Some(now);
        let outputs = &mut pipeline.loaded[0].indicators;
        outputs[0] = Indicator {
            last: Some(now),
            active: true,
            value: 1.0,
        };
        outputs[1].last = Some(now);
    }
    assert_eq!(library.activity(), vec![("psvrp.swipes".to_string(), 1, 2)]);
    library.pipeline.lock().unwrap().reset();
    assert!(library.activity().is_empty());
}

#[test]
fn native_hand_outputs_keep_order_and_only_capture_their_own_pointer() {
    let mut config = defaults();
    for entry in &mut config[1..] {
        for key in ["pinch", "left_pinch"] {
            entry.bindings.insert(
                key.into(),
                targets(["steamvr.hmd", "steamvr.left", "steamvr.right"]),
            );
        }
    }
    let p = Pipeline::compile(&config).unwrap();
    for (i, keys) in [
        (1, ["pinch", "movement", "left_pinch", "left_movement"]),
        (2, ["pinch", "strength", "left_pinch", "left_strength"]),
    ] {
        assert_eq!(
            p.loaded[i]
                .manifest
                .outputs
                .iter()
                .map(|o| o.id.as_str())
                .collect::<Vec<_>>(),
            keys
        );
    }
    for (name, flags) in [
        ("psvrp_pinch", [0, 0, 1]),
        ("psvrp_left_pinch", [0, 1, 0]),
        ("psvrp_scroll_lock", [0, 0, 2]),
        ("psvrp_left_scroll_lock", [0, 2, 0]),
    ] {
        let actual = p
            .graph
            .sources
            .iter()
            .filter(|s| s.component.name == name)
            .map(|s| s.component.flags)
            .collect::<Vec<_>>();
        assert_eq!(actual, flags);
    }
}

#[test]
fn independent_index_loss_and_reconnect_require_fresh_open_hand() {
    let mut p = Pipeline::compile(&defaults()).unwrap();
    let [left, right, ls, rs] = [
        "psvrp_left_pinch",
        "psvrp_pinch",
        "psvrp_left_strength",
        "psvrp_strength",
    ]
    .map(|name| slot(&p, name));
    let press = |ms| {
        let mut h = both(ms, 0.012, 0.05);
        h.hands[0].strength = 0.9;
        h.hands[1].strength = 0.3;
        h
    };
    p.recognize(&both(0, 0.05, 0.05), &pose());
    let s = p.recognize(&press(33), &pose()).signals;
    assert!(s[left].active && s[right].active);
    assert_eq!([s[ls].values[0], s[rs].values[0]], [0.9, 0.3]);
    let mut lost = press(44);
    lost.hands[0].valid = 0;
    let s = p.recognize(&lost, &pose()).signals;
    assert!(!s[left].active && !s[ls].active && s[right].active);
    let s = p.recognize(&press(55), &pose()).signals;
    assert!(!s[left].active && s[right].active);
    let mut reopened = press(66);
    reopened.hands[0].joints[10][0] = 0.05;
    p.recognize(&reopened, &pose());
    let s = p.recognize(&press(99), &pose()).signals;
    assert!(s[left].active && s[right].active);
    p.reset();
    let s = p.recognize(&press(110), &pose()).signals;
    assert!(!s[left].active && !s[right].active);
}

#[test]
fn both_sticks_have_separate_origins_and_reset_on_tracking_loss() {
    let mut p = Pipeline::compile(&defaults()).unwrap();
    let [left, right, lm, rm] = [
        "psvrp_left_scroll_lock",
        "psvrp_scroll_lock",
        "psvrp_left_move",
        "psvrp_move",
    ]
    .map(|name| slot(&p, name));
    let held = |ms, offset: f32| {
        let mut h = both(ms, 0.05, 0.012);
        h.hands[0].joints[0][0] = -0.2 - offset;
        h.hands[1].joints[0][0] = 0.2 + offset;
        h
    };
    for ms in [0, 33] {
        p.recognize(&both(ms, 0.05, 0.05), &pose());
    }
    let s = p.recognize(&held(44, 0.), &pose()).signals;
    assert!(s[left].active && s[right].active);
    assert_eq!([s[lm].values, s[rm].values], [[0.; 7]; 2]);
    let s = p.recognize(&held(55, 0.09), &pose()).signals;
    assert_eq!([s[lm].values[0], s[rm].values[0]], [-1., 1.]);
    let mut lost = held(66, 0.09);
    lost.hands[1].valid = 0;
    let s = p.recognize(&lost, &pose()).signals;
    assert!(s[left].active && s[lm].active && !s[right].active && !s[rm].active);
    let s = p.recognize(&held(77, 0.09), &pose()).signals;
    assert!(s[left].active && !s[right].active);
    let s = p.recognize(&Hands::default(), &pose()).signals;
    assert!(s.iter().all(|s| !s.active));
    let s = p.recognize(&held(88, 0.09), &pose()).signals;
    assert!([left, right, lm, rm].iter().all(|&i| !s[i].active));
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

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "psvrp-gesture-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn old_config_adds_only_missing_left_defaults_and_unbind_survives_reload() {
    let mut old = defaults();
    for e in &mut old {
        e.bindings.retain(|key, _| !key.starts_with("left_"));
    }
    for v in [2, 3] {
        let entries = decode(json!({"version":v,"modules":old})).unwrap();
        assert_eq!(json!(entries), json!(defaults()));
    }
    old[1].enabled = false;
    old[1].bindings.insert("movement".into(), Vec::new());
    old[2]
        .bindings
        .insert("strength".into(), targets(["psvrp.volume"]));
    old[2]
        .bindings
        .insert("pinch".into(), targets(["steamvr.right", "psvrp.mic_mute"]));
    let dir = temp_dir();
    let path = dir.join("gestures-v1.json");
    fs::write(&path, json!({"version":3,"modules":old}).to_string()).unwrap();
    let mut lib = Library::load(path.clone());
    assert!(lib.error.is_none());
    let [_, middle, index] = &lib.entries[..] else {
        panic!()
    };
    assert!(!middle.enabled);
    assert!(!middle.bindings.contains_key("left_movement"));
    assert_eq!(index.bindings["strength"], targets(["psvrp.volume"]));
    assert!(!index.bindings.contains_key("left_strength"));
    assert_eq!(index.bindings["pinch"], old[2].bindings["pinch"]);
    assert_eq!(index.bindings["left_pinch"], targets(["steamvr.left"]));
    lib.bind("psvrp.index", "left_pinch".into(), Vec::new())
        .unwrap();
    lib.bind(
        "psvrp.middle",
        "left_pinch".into(),
        targets(["psvrp.mic_mute"]),
    )
    .unwrap();
    let restored = Library::load(path.clone());
    assert_eq!(restored.status(), lib.status());
    assert!(restored.entries[2].bindings["left_pinch"].is_empty());
    assert_eq!(
        restored.entries[1].bindings["left_pinch"],
        targets(["psvrp.mic_mute"])
    );
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn left_rebind_clears_live_slot_without_affecting_right_hand() {
    let mut entries = defaults();
    let old = Pipeline::compile(&entries).unwrap();
    let left = slot(&old, "psvrp_left_pinch");
    let right = slot(&old, "psvrp_pinch");
    entries[2]
        .bindings
        .insert("left_pinch".into(), targets(["psvrp.mic_mute"]));
    let mut p = Pipeline::compile(&entries).unwrap();
    p.graph.attach(Some(old.graph.sources));
    assert!(p.graph.restart());
    p.recognize(&both(0, 0.05, 0.05), &pose());
    let f = p.recognize(&both(33, 0.012, 0.05), &pose());
    assert!(!f.signals[left].active && f.signals[right].active);
    assert_eq!(f.pinches, [1, 1]);
    assert_eq!(f.controls[4], Some(1.));
}

#[test]
fn imports_are_copied_unbound_and_transactional() {
    let dir = temp_dir();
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
    let lock = slot(&p, "psvrp_scroll_lock");
    assert!(p.recognize(&sample(44, 0.01, 0.05), &pose()).signals[lock].active);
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
    let lock = slot(&p, "psvrp_scroll_lock");
    let palm = p.graph.sources.len() - 1;
    let f = run(&mut p);
    assert!(f.signals[lock].active && f.signals[palm].active);
    assert_eq!(f.signals[palm].values[6], 1.);
    assert_eq!(f.controls, [Some(1.), None, None, None, Some(1.)]);
    p.graph.attach(before.graph.session.clone());
    assert!(p.graph.restart());
    let f = run(&mut p);
    assert!(f.signals[lock].active && !f.signals[palm].active);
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
fn passthrough_feature_gates_all_inputs_without_replaying_the_held_axis() {
    use crate::settings::{Dial, Passthrough, Press};
    let mut c = routing::Controls::default();
    let mapping = Dial {
        press: Press::PassthroughToggle,
        ..Default::default()
    };
    c.environment(Environment::new(Passthrough::default(), true, true));
    c.update([None; 5], [false; 6]);
    let held = [Some(1.), Some(0.75), None, Some(0.4), None];
    c.update(held, [true; 6]);
    c.dial(mapping, -503, true);
    assert_eq!(c.take().unwrap()[4], 8);
    let enabled = Passthrough {
        enabled: true,
        arms: true,
        ..Default::default()
    };
    c.environment(Environment::new(enabled, true, true));
    c.update(held, [true; 6]);
    assert!(c.take().is_none());
    c.dial(mapping, -503, false);
    let arm = c.take().unwrap();
    assert_eq!(c.passthrough_pct(), 0);
    assert!(c.arm_only());
    assert_eq!(arm[4], 0x63);
    assert_eq!(arm[8..12], 1f32.to_le_bytes());
    assert_eq!(arm[12..16], 0f32.to_le_bytes());
    c.dial(mapping, -754, false);
    let fade = c.take().unwrap();
    assert!(!c.arm_only());
    assert_eq!(fade[4], 3);
    let alpha = f32::from_le_bytes(fade[12..16].try_into().unwrap());
    assert!((0.1..0.13).contains(&alpha));
    assert_eq!(c.passthrough_pct(), (alpha * 100.).round() as u8);
    c.environment(Environment::new(
        Passthrough {
            protect_overlay: true,
            ..enabled
        },
        true,
        true,
    ));
    assert_eq!(c.take().unwrap()[4], 0xe0);
    assert_eq!(c.passthrough_pct(), (alpha * 100.).round() as u8);
    c.environment(Environment::new(Passthrough::default(), true, true));
    let off = c.take().unwrap();
    assert_eq!(off[4], 0x21);
    assert_eq!(c.passthrough_pct(), 0);
    assert_eq!(off[8..12], 0f32.to_le_bytes());
    c.environment(Environment::new(enabled, true, true));
    assert!(c.take().is_none());
}

#[test]
fn disabling_arm_only_keeps_the_background_virtual() {
    use crate::settings::{Dial, Passthrough};
    let mut c = routing::Controls::default();
    let mut policy = Passthrough {
        enabled: true,
        arms: true,
        ..Default::default()
    };
    c.environment(Environment::new(policy, true, true));
    c.dial(Dial::default(), -503, false);
    assert_eq!(c.take().unwrap()[4], 0x63);
    policy.arms = false;
    c.environment(Environment::new(policy, true, true));
    let closed = c.take().unwrap();
    assert_eq!(closed[4], 0x23);
    assert_eq!(closed[8..16], [0; 8]);
    c.dial(Dial::default(), -1257, false);
    assert_eq!(c.take().unwrap()[12..16], 0.25f32.to_le_bytes());
    policy.arms = true;
    c.environment(Environment::new(policy, true, true));
    let fade = c.take().unwrap();
    let amount = f32::from_le_bytes(fade[12..16].try_into().unwrap());
    assert!((0.25 - amount).abs() < 0.005);
}

#[test]
fn arm_only_is_reversible_and_a_press_in_the_closed_detent_opens_the_view() {
    use crate::settings::{Dial, Passthrough, Press};
    let mut c = routing::Controls::default();
    let mapping = Dial {
        press: Press::PassthroughToggle,
        ..Default::default()
    };
    c.environment(Environment::new(
        Passthrough {
            enabled: true,
            arms: true,
            ..Default::default()
        },
        true,
        true,
    ));
    for (turns, pressed, mask, visible, amount) in [
        (-99, false, 3, 0f32, 0f32),
        (0, true, 0x63, 1., 1.),
        (4525, false, 3, 1., 0.),
        (503, false, 0x23, 0., 0.),
        (-503, false, 0x63, 1., 0.),
        (0, true, 0x23, 0., 0.),
        (0, true, 0x63, 1., 0.),
    ] {
        c.dial(mapping, turns, pressed);
        let packet = c.take().unwrap();
        assert_eq!(packet[4], mask);
        assert_eq!(packet[8..12], visible.to_le_bytes());
        assert_eq!(packet[12..16], amount.to_le_bytes());
    }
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
fn a_static_gesture_does_not_overwrite_a_dial_adjustment() {
    use crate::settings::{Dial, Rotation};
    let mut c = routing::Controls::default();
    let mut inputs = [None, Some(0.5), Some(1.), Some(0.5), None];
    c.update(inputs, [false; 6]);
    assert_eq!(c.take().unwrap()[4], 14);
    for rotation in [
        Rotation::Passthrough,
        Rotation::Volume,
        Rotation::Brightness,
    ] {
        c.dial(
            Dial {
                enabled: true,
                rotation,
                ..Dial::default()
            },
            -1257,
            false,
        );
    }
    c.update(inputs, [false; 6]);
    let packet = c.take().unwrap();
    assert_eq!(packet[4], 15);
    for (i, value) in [1_f32, 0.75, 0.75, 0.25].into_iter().enumerate() {
        assert_eq!(packet[8 + 4 * i..12 + 4 * i], value.to_le_bytes());
    }
    c.update(inputs, [false; 6]);
    assert!(c.take().is_none());
    inputs[1] = Some(0.6);
    c.update(inputs, [false; 6]);
    assert_eq!(c.take().unwrap()[4], 2);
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
    assert_eq!(buttons, [(1, 2), (2, 2), (1, 1), (2, 1)]);
    assert!(graph.sources.iter().all(|s| s.component.device != 0));
}
