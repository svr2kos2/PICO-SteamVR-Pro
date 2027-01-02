use super::super::{HeadsetPacket, Shared};
use super::*;
use crate::{
    gestures::Controls,
    settings::{Press, Rotation},
};

const MAPPING: Dial = Dial {
    rotation: Rotation::Passthrough,
    press: Press::PassthroughToggle,
};

fn packet(seq: u32) -> Sample {
    Sample {
        flags: 0x207,
        seq,
        epoch: 1,
        report: 0x9203,
        extra: Extra {
            bits: 1,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn xr_focus_changes_without_resetting_physical_input_and_expires() {
    let bytes = fixture(include_str!("../../../../../protocol/fixtures/xhi2.hex"));
    let now = Instant::now();
    let mut link = Link {
        serial: 7,
        ..Default::default()
    };
    for (i, code) in [0u8, 2, 1, 3, 2].into_iter().enumerate() {
        let mut wire = bytes.clone();
        wire[8..12].copy_from_slice(&(11 + i as u32).to_be_bytes());
        wire[52] = (code << 4) | (2 << 2);
        let HeadsetPacket::Dial(s) = HeadsetPacket::read(&mut wire.as_slice()).unwrap() else {
            panic!()
        };
        link.receive(s, now).unwrap();
        let status = link.status(now);
        let mut update = super::super::InputUpdate::default();
        link.update_overview(now, &mut update);
        let expected = [None, Some(false), Some(true), None][code as usize];
        assert_eq!(status.xr_focused, expected);
        assert_eq!(link.xr_focused(now), expected);
        assert_eq!(link.xr_focused(now + ACTIVE), None);
        assert_eq!(update.xr_focused, expected);
        assert_eq!(update.gaze_sampling, Some(true));
        assert!(status.focused && status.rotating);
        let mut stale = super::super::InputUpdate::default();
        link.update_overview(now + ACTIVE, &mut stale);
        assert_eq!(stale.xr_focused, None);
    }
    assert_eq!(link.status(now + ACTIVE).xr_focused, None);
}

#[test]
fn overview_distinguishes_stopped_sampling_and_unsupported_until_expiry() {
    let now = Instant::now();
    for (code, expected) in [(0, None), (1, Some(false)), (2, Some(true))] {
        let mut link = Link::default();
        let s = Sample {
            extra: Extra {
                bits: (code << 26) | (1 << 13) | (2 << 9) | 1,
                ..Default::default()
            },
            ..packet(1)
        };
        link.receive(s, now).unwrap();
        let mut update = super::super::InputUpdate::default();
        link.update_overview(now, &mut update);
        assert_eq!(update.gaze_sampling, expected);
        assert_eq!(link.status(now).gaze_sampling, expected);
        assert_eq!(update.arm_active, Some(true));
        assert_eq!(update.passthrough_shown, Some(true));
        let mut stale = super::super::InputUpdate::default();
        link.update_overview(now + IDLE, &mut stale);
        assert_eq!(stale.gaze_sampling, None);
        assert_eq!(stale.arm_active, None);
    }
}

#[test]
fn panel_turn_direction_is_independent_of_clicks_and_does_not_consume_motion() {
    let now = Instant::now();
    let mut link = Link::default();
    let mut s = Sample {
        flags: 5,
        report: 0x9003,
        ..packet(1)
    };
    link.receive(s, now).unwrap();
    assert_eq!(link.turn_direction(now), Some(0));
    for delta in [16i64, -9] {
        s.seq += 1;
        s.events += 1;
        s.total += delta;
        let at = now + Duration::from_millis(180 * (s.events - 1));
        link.receive(s, at).unwrap();
        let later = at + Duration::from_millis(90);
        assert_eq!(link.turn_direction(later), Some(delta.signum() as i8));
        assert_eq!(link.button_state(later), None);
        assert_eq!(link.steam_input(later), (0, 0));
        let (_, turns, pressed) = link.outbound(later).1.unwrap();
        assert_eq!((turns, pressed), (delta, false));
        assert_eq!(
            link.turn_direction(at + Duration::from_millis(150)),
            Some(0)
        );
    }
    assert_eq!(link.turn_direction(now + Duration::from_millis(500)), None);
}

#[test]
fn passive_buttons_are_only_for_display_even_with_no_capture() {
    let now = Instant::now();
    let mut link = Link::default();
    link.remap(MAPPING);
    let mut s = Sample {
        flags: 4,
        report: 0x8003,
        extra: Extra {
            bits: 1 | 1 << 17,
            ..Default::default()
        },
        ..packet(1)
    };
    link.receive(s, now).unwrap();
    assert_eq!(link.button_state(now), Some(0));
    s.seq += 1;
    s.extra.bits |= (15 << 18) | (15 << 22);
    link.receive(s, now).unwrap();
    assert_eq!(link.button_state(now), Some(15));
    assert_eq!(link.steam_input(now), (0, 0));
    assert_eq!(link.status(now).held, 0);
    assert_eq!(link.status(now).intercept, 0);
    s.seq += 1;
    s.extra.bits &= !(15 << 18);
    link.receive(s, now).unwrap();
    assert_eq!(link.button_state(now + Duration::from_millis(50)), Some(15));
    assert_eq!(link.button_state(now + Duration::from_millis(90)), Some(0));
    assert!(link.outbound(now).1.is_none());

    // A complete crown tap in one packet still lights up the panel.
    let now = now + Duration::from_millis(100);
    s.seq += 1;
    s.extra.bits ^= 2 << 22;
    link.receive(s, now).unwrap();
    assert_eq!(link.button_state(now), Some(2));
    assert!(link.outbound(now).1.is_none());
    let now = now + ACTIVE;
    assert_eq!(link.button_state(now), None);
    assert_eq!(link.steam_input(now), (0, 0));
    s.seq += 1;
    s.epoch += 1;
    s.flags = 0;
    link.receive(s, now).unwrap();
    assert_eq!(link.button_state(now), None);
    s.flags = 4;
    for report in [0x8000, 0x8001, 0xa003] {
        s.seq += 1;
        s.epoch += 1;
        s.report = report;
        link.receive(s, now).unwrap();
        assert_eq!(link.button_state(now), None);
    }
}

#[test]
fn mixed_keys_only_forward_selected_actions_and_old_peers_still_work() {
    let now = Instant::now();
    let mut link = Link::default();
    let mut s = packet(1);
    s.extra = Extra {
        bits: 1 | 1 << 17,
        ..Default::default()
    };
    link.receive(s, now).unwrap();
    s.seq += 1;
    s.flags |= 2 << 4;
    s.presses[1] += 1;
    s.extra.bits |= 15 << 18;
    link.receive(s, now).unwrap();
    assert_eq!(link.button_state(now), Some(15));
    assert_eq!(link.steam_input(now), (2, 0));
    s.seq += 1;
    s.extra.bits = 1;
    link.receive(s, now).unwrap();
    assert_eq!(link.button_state(now), Some(2));
}

#[test]
fn steam_keys_require_new_edges_and_expire() {
    let mut link = Link::default();
    let at = Instant::now();
    let mut s = Sample {
        flags: 0xf17,
        report: 0x9f03,
        presses: [1, 0, 0, 0],
        ..packet(1)
    };
    link.receive(s, at).unwrap();
    s.seq += 1;
    link.receive(s, at).unwrap();
    assert_eq!(link.steam_input(at), (0, 0)); // already down on connect
    s.seq += 1;
    s.flags = 0xfa7;
    s.presses = [1, 1, 1, 1]; // volume up completed between two samples
    s.events = 1;
    s.total = -198;
    link.receive(s, at).unwrap();
    assert_eq!(link.steam_input(at), (14, -127));
    assert_eq!(link.steam_input(at + Duration::from_millis(65)), (10, 0));
    assert_eq!(link.steam_input(at + ACTIVE), (0, 0));
    s.seq += 1;
    s.epoch += 1;
    link.receive(s, at + ACTIVE).unwrap();
    assert_eq!(link.steam_input(at + ACTIVE), (0, 0));
    s.seq += 1;
    s.flags = 0xfb7;
    s.presses[0] += 1;
    link.receive(s, at + ACTIVE).unwrap();
    assert_eq!(link.steam_input(at + ACTIVE), (1, 0));
    link.request(PAUSE, at + ACTIVE).unwrap();
    assert_eq!(link.steam_input(at + ACTIVE), (0, 0));
}

#[test]
fn steam_keys_respect_mask_and_focus() {
    let mut link = Link::default();
    link.configure(Some(Capture {
        settings: 1,
        home: false,
    }));
    let at = Instant::now();
    let mut s = Sample {
        flags: 0xf07,
        report: 0x9f03,
        ..packet(1)
    };
    link.receive(s, at).unwrap();
    s.seq += 1;
    s.flags = 0xff7;
    s.presses = [1; 4];
    link.receive(s, at).unwrap();
    assert_eq!(link.steam_input(at), (1, 0));
    s.seq += 1;
    s.flags = 0;
    s.epoch += 1;
    s.presses = [0; 4];
    link.receive(s, at).unwrap();
    assert_eq!(link.steam_input(at), (0, 0));
}

fn fixture(hex: &str) -> Vec<u8> {
    let hex: String = hex.split_ascii_whitespace().collect();
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn extended_vectors_and_independent_home_ack() {
    let cmd = fixture(include_str!("../../../../../protocol/fixtures/xhc2.hex"));
    assert_eq!(command(7, HOME_ON).as_slice(), cmd);
    let bytes = fixture(include_str!("../../../../../protocol/fixtures/xhi2.hex"));
    assert_eq!(bytes.len(), 72);
    assert!(HeadsetPacket::read(&mut &bytes[..71]).is_err());
    let mut wire = bytes.as_slice();
    let HeadsetPacket::Dial(mut s) = HeadsetPacket::read(&mut wire).unwrap() else {
        panic!()
    };
    assert!(wire.is_empty());
    assert_eq!(
        (s.flags, s.seq, s.epoch, s.total, s.events, s.report),
        (0x327, 11, 3, -1257, 42, 0x7d303)
    );
    let now = Instant::now();
    let mut link = Link {
        serial: 7,
        ..Default::default()
    };
    link.receive(s, now).unwrap();
    let status = link.status(now);
    assert!(status.home && status.navigation && status.allow_input);
    assert!(status.arm_supported && status.arm_active && !status.arm_unavailable);
    assert_eq!(status.accessibility, Some(true));
    assert_eq!(status.service_bound, Some(true));
    assert_eq!(status.power_allowlisted, None);
    assert_eq!(status.can_open_by_app, Some(false));
    assert_eq!(status.mask_enabled, Some(true));
    assert_eq!(status.passthrough, Some(true));
    let target = link.target(Some(true), now).unwrap();
    assert_eq!(target.nonce, std::array::from_fn(|i| i as u8 + 1));
    assert_eq!(target.missing, 0);
    assert!(serde_json::to_value(status).unwrap().get("nonce").is_none());
    assert!(link.request(34, now).is_err());
    link.configure(Some(Capture {
        settings: 19,
        home: false,
    }));
    assert_eq!(link.outbound(now).0, Some(command(8, HOME_OFF)));
    s.seq += 1;
    s.report = 0x89303;
    s.extra.bits &= !(1 << 11);
    link.receive(s, now).unwrap();
    let status = link.status(now);
    assert!(!status.pending && !status.failed && !status.navigation && !status.home);
    assert_eq!(status.settings, 19);
    let later = now + ACTIVE;
    assert!(link.target(Some(true), later).is_none());
    assert_eq!(link.status(later).accessibility, None);
    s.seq += 1;
    s.extra.nonce = [0; 16];
    assert!(link.receive(s, later).is_err());
}

#[test]
fn binding_target_requires_matching_grant_and_service_bits() {
    let now = Instant::now();
    for (report, bits, expected) in [
        (1, 0x0d, Some(false)),
        (3, 0x15, Some(true)),
        (1, 0x15, None),
        (3, 0x0d, None),
        (0, 0x0d, None),
        (1, 0x0c, None),
        (1, 0x0b, None),
        (1, 0x05, None),
    ] {
        let mut link = Link::default();
        link.receive(
            Sample {
                flags: 4,
                report: 0x8000 | report,
                extra: Extra {
                    bits,
                    nonce: [1; 16],
                },
                ..packet(1)
            },
            now,
        )
        .unwrap();
        assert_eq!(link.target(None, now).unwrap().service_bound, expected);
        assert!(link.target(None, now + IDLE).is_none());
    }
}

#[test]
fn extended_power_state_survives_framing_without_changing_binding_or_session() {
    let mut wire = fixture(include_str!("../../../../../protocol/fixtures/xhi2.hex"));
    let base = u32::from_be_bytes(wire[52..56].try_into().unwrap());
    let now = Instant::now();
    for (bits, expected) in [(0, None), (1, Some(false)), (2, Some(true)), (3, None)] {
        wire[52..56].copy_from_slice(&(base | bits << 15).to_be_bytes());
        let HeadsetPacket::Dial(s) = HeadsetPacket::read(&mut wire.as_slice()).unwrap() else {
            panic!()
        };
        let mut link = Link {
            serial: 7,
            ..Default::default()
        };
        link.receive(s, now).unwrap();
        let status = link.status(now);
        let target = link.target(None, now).unwrap();
        assert_eq!(status.power_allowlisted, expected);
        assert_eq!(target.power_allowlisted, expected);
        assert_eq!(target.nonce, std::array::from_fn(|i| i as u8 + 1));
        assert!(status.authorized && status.bound && status.arm_active);
        assert_eq!(link.status(now + ACTIVE).power_allowlisted, None);
    }
}

#[test]
fn arm_target_is_separate_from_manual_accessibility_and_requires_extension() {
    let now = Instant::now();
    let ready = (2 << 1) | (2 << 5) | (2 << 7);
    for (bits, missing) in [
        (ready, 0),
        (ready | (1 << 3), 0),
        (ready ^ (3 << 1), 1),
        (ready ^ (3 << 5), 2),
        (ready ^ (3 << 7), 4),
        (ready ^ (2 << 5), 0), // unreadable
        (ready ^ (2 << 7), 0),
        (ready | (1 << 5), 2), // read successfully, not a binary value
        (ready | (1 << 7), 4),
        (0, 1),
    ] {
        let mut link = Link::default();
        let extra = Extra {
            bits: bits | (1 << 12),
            nonce: [42; 16],
        };
        let s = Sample {
            flags: 4,
            report: 0x8000,
            extra,
            ..packet(1)
        };
        link.receive(s, now).unwrap();
        assert_eq!(link.target(Some(true), now).unwrap().missing, missing);
        let disabled = link.target(None, now).unwrap();
        assert_eq!(disabled.arms, None);
        assert_eq!(disabled.missing, missing & crate::adb::ACCESSIBILITY);
        assert!(!link.status(now).allow_input);
        link.configure(Some(Capture {
            settings: 0,
            home: true,
        }));
        assert!(link.outbound(now).0.is_none());
        assert!(link.request(16, now).is_err());
    }
    for (bits, missing_when_off) in [
        (ready, 8),                         // enable=1 -> MASK_OFF
        ((ready ^ (3 << 7)), 0),            // enable=0 -> clean
        ((ready ^ (2 << 7)), 0),            // Unknown, don't write blindly.
        ((ready | (1 << 7)), 8),            // Empty is not a confirmed 0.
        ((ready ^ (3 << 5)), 10),           // canopenbyapp=1, enable=1 -> CAN_OPEN | MASK_OFF
        ((ready ^ (3 << 1)) ^ (3 << 7), 1), // accessibility missing, enable=0 -> ACCESSIBILITY only
    ] {
        let mut link = Link::default();
        let s = Sample {
            flags: 4,
            report: 0x8000,
            extra: Extra {
                bits: bits | (1 << 12),
                nonce: [42; 16],
            },
            ..packet(1)
        };
        link.receive(s, now).unwrap();
        let target = link.target(Some(false), now).unwrap();
        assert_eq!(target.missing, missing_when_off);
        if bits & (3 << 7) == 0 {
            assert_eq!(target.mask_enabled, None);
        }
        let mut old = Link::default();
        old.receive(
            Sample {
                extra: Extra {
                    bits,
                    nonce: [42; 16],
                },
                ..s
            },
            now,
        )
        .unwrap();
        for want in [true, false] {
            let t = old.target(Some(want), now).unwrap();
            assert_eq!(t.arms, None);
            assert_eq!(t.missing, missing_when_off & crate::adb::ACCESSIBILITY);
        }
    }
    let mut link = Link::default();
    let extra = Extra {
        bits: ready,
        nonce: [0; 16],
    };
    link.receive(
        Sample {
            flags: 4,
            report: 0x8000,
            extra,
            ..packet(1)
        },
        now,
    )
    .unwrap();
    assert!(link.target(Some(true), now).is_none());
}

#[test]
fn only_segmentation_requires_both_fresh_mask_flags() {
    let shared = Shared::default();
    let all = Passthrough {
        enabled: true,
        arms: true,
        protect_overlay: true,
        projection_correction: false,
        vrchat_osc: false,
    };
    shared.preferences().passthrough = all;
    let unsupported = Environment::new(all, false, false);
    let overlay = Environment::new(all, true, false);
    let segment = Environment::new(all, true, true);
    assert_eq!(shared.environment(), unsupported);
    let now = Instant::now();
    let mut link = Link::default();
    let mut first = Sample {
        flags: 4,
        report: 0x8000,
        extra: Extra::default(),
        ..packet(1)
    };
    link.receive(first, now).unwrap();
    shared.connect_headset(true, Some(link));
    assert_eq!(shared.environment(), unsupported);
    for (bits, expected) in [
        (0x144, unsupported), // Both flags, no extension capability.
        (0x1000, overlay),    // No reports of any permission or flag.
        (0x1040, overlay),
        (0x1100, overlay),
        (0x1124, overlay), // Accessibility cannot replace a missing mask flag.
        (0x1140, segment), // No accessibility, binding or local crown grant.
        (0x1142, segment), // Explicitly denied accessibility.
    ] {
        first.seq += 1;
        first.extra.bits = bits;
        shared.receive_headset(first).unwrap();
        assert_eq!(shared.environment(), expected);
    }
    first.seq += 1;
    first.extra.bits |= 1 << 14;
    shared.receive_headset(first).unwrap();
    assert_eq!(shared.environment(), segment);
    assert!(
        shared
            .headset()
            .as_mut()
            .unwrap()
            .status(Instant::now())
            .arm_unavailable
    );
    shared.preferences().passthrough.enabled = false;
    assert_eq!(
        shared.environment(),
        Environment::new(Passthrough::default(), true, false)
    );
    shared.preferences().passthrough.enabled = true;
    shared.headset().as_mut().unwrap().last = Some((now - IDLE, first));
    assert_eq!(shared.environment(), overlay);
    shared.connect_headset(false, None);
    assert_eq!(shared.environment(), unsupported);
    assert_eq!(shared.preferences().passthrough, all);
}

#[test]
fn ctl1_keeps_the_arm_interval_private_and_resumes_at_the_same_position() {
    let now = Instant::now();
    let mut link = Link::default();
    let mut input = Sample {
        flags: 4,
        report: 0x8000,
        extra: Extra {
            bits: 0x1000,
            nonce: [0; 16],
        },
        ..packet(1)
    };
    let policy = Passthrough {
        enabled: true,
        arms: true,
        protect_overlay: true,
        projection_correction: false,
        vrchat_osc: false,
    };
    let mut c = Controls::default();
    link.receive(input, now).unwrap();
    c.environment(link.environment(policy, now));
    // Even with no accessibility permission, service or mask flags, overlay
    // protection is available. The first 503 ticks must not expose the room.
    read_change(&mut c, 0xa0);
    c.dial(MAPPING, -503, false);
    assert_eq!(&read_change(&mut c, 3)[..2], &[0., 0.]);
    input.seq += 1;
    input.extra.bits = 0x1142;
    link.receive(input, now).unwrap();
    c.environment(link.environment(policy, now));
    assert_eq!(&read_change(&mut c, 0xe3)[..2], &[1., 0.]);
    c.environment(link.environment(policy, now + IDLE));
    assert_eq!(&read_change(&mut c, 0xa3)[..2], &[0., 0.]);
    c.dial(MAPPING, -754, false);
    let amount = read_change(&mut c, 3)[1];
    assert!((0.1..0.13).contains(&amount));
    input.seq += 1;
    link.receive(input, now + IDLE).unwrap();
    c.environment(link.environment(policy, now + IDLE));
    assert_eq!(&read_change(&mut c, 0xe3)[..2], &[1., amount]);
    input.seq += 1;
    input.extra.bits = 0x1000;
    link.receive(input, now + IDLE).unwrap();
    c.environment(link.environment(policy, now + IDLE));
    assert_eq!(&read_change(&mut c, 0xa3)[..2], &[1., amount]);
}

#[test]
fn unsupported_ctl1_never_uses_extension_bits_and_keeps_ordinary_passthrough() {
    let mut c = Controls::default();
    let shared = Shared::default();
    shared.preferences().passthrough = Passthrough {
        enabled: true,
        arms: false,
        protect_overlay: true,
        projection_correction: true,
        vrchat_osc: false,
    };
    c.environment(shared.environment());
    assert!(c.take().is_none());
    c.dial(MAPPING, -1257, false);
    assert_eq!(&read_change(&mut c, 3)[..2], &[1., 0.25]);
    c.suspend();
    shared.connect_headset(true, None);
    shared.preferences().passthrough.arms = true;
    c.environment(shared.environment());
    c.dial(MAPPING, -503, false);
    assert_eq!(&read_change(&mut c, 3)[..2], &[0., 0.]);
    c.dial(MAPPING, -4525, false);
    assert_eq!(&read_change(&mut c, 3)[..2], &[1., 1.]);
    c.dial(MAPPING, 4525, false);
    assert_eq!(&read_change(&mut c, 3)[..2], &[0., 0.]);
}

#[test]
fn offline_environment_can_be_enabled_edited_and_reactivated() {
    use super::super::Controller;
    use crate::{
        audio::Audio,
        settings::{Preferences, persist},
    };
    let dir = std::env::temp_dir().join(format!("psvrp-pass-{}", std::process::id()));
    let path = dir.join("settings-v1.json");
    assert!(!path.exists());
    let mut initial = Preferences::default();
    initial.passthrough.enabled = true;
    persist(&initial, &path).unwrap();
    let mut controller = Controller::new(dir.join("video-v1.json"), false, Audio::default());
    let mut pass = Passthrough {
        enabled: true,
        arms: true,
        protect_overlay: true,
        projection_correction: true,
        vrchat_osc: false,
    };
    controller.set_passthrough(pass).unwrap();
    assert_eq!(Preferences::load(&path).passthrough, pass);
    assert_eq!(controller.shared.take_projection_change(), Some(true));
    assert_eq!(
        controller.shared.environment(),
        Environment::new(pass, false, false)
    );
    pass.enabled = false;
    controller.set_passthrough(pass).unwrap();
    assert_eq!(controller.shared.take_projection_change(), None);
    pass.projection_correction = false;
    controller.set_passthrough(pass).unwrap();
    assert_eq!(controller.shared.take_projection_change(), Some(false));
    pass.projection_correction = true;
    controller.set_passthrough(pass).unwrap();
    pass.enabled = true;
    controller.set_passthrough(pass).unwrap();
    assert_eq!(controller.shared.take_projection_change(), Some(true));
    assert_eq!(controller.shared.take_projection_change(), None);
    assert_eq!(controller.passthrough(), pass);
    assert_eq!(Preferences::load(&path).passthrough, pass);
    drop(controller);
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn sync_times_out_without_a_busy_loop_and_retries_after_grant_returns() {
    let now = Instant::now();
    let mut link = Link::default();
    link.configure(Some(Capture {
        settings: 0,
        home: false,
    }));
    link.receive(packet(1), now).unwrap();
    assert_eq!(link.outbound(now).0, Some(command(1, 0)));
    let later = now + TIMEOUT;
    link.receive(packet(2), later).unwrap();
    assert!(link.outbound(later).0.is_none());
    assert!(link.status(later).failed);
    link.receive(packet(3), later).unwrap();
    assert!(link.outbound(later).0.is_none());
    link.receive(
        Sample {
            flags: 4,
            epoch: 2,
            report: 0x8000,
            ..packet(4)
        },
        later,
    )
    .unwrap();
    assert!(link.outbound(later).0.is_none());
    link.receive(
        Sample {
            epoch: 3,
            ..packet(5)
        },
        later,
    )
    .unwrap();
    assert_eq!(link.outbound(later).0, Some(command(2, 0)));
    link.request(PAUSE, later).unwrap();
    assert_eq!(link.outbound(later).0, Some(command(3, PAUSE)));
    let escaped = Sample {
        epoch: 4,
        flags: 0,
        report: 0x3b203,
        ..packet(6)
    };
    link.receive(escaped, later).unwrap();
    assert_eq!(link.outbound(later).0, Some(command(4, 0)));
    assert!(link.status(later).paused);
}

#[test]
fn saved_capture_reconciles_after_authorization_and_preserves_escape() {
    let now = Instant::now();
    let mut link = Link::default();
    link.configure(Some(Capture {
        settings: 16,
        home: true,
    }));
    let mut s = Sample {
        flags: 0,
        report: 0xa000,
        extra: Extra::default(),
        ..packet(1)
    };
    link.receive(s, now).unwrap();
    assert!(link.outbound(now).0.is_none());
    s.seq += 1;
    s.extra.bits = 1;
    s.report |= 1;
    link.receive(s, now).unwrap();
    assert_eq!(link.outbound(now).0, Some(command(1, 16)));
    link.configure(Some(Capture {
        settings: 18,
        home: true,
    }));
    link.configure(Some(Capture {
        settings: 19,
        home: true,
    }));
    assert!(link.outbound(now).0.is_none());
    s.seq += 1;
    s.report = 0x1b001;
    link.receive(s, now).unwrap();
    assert_eq!(link.outbound(now).0, Some(command(2, 19)));
    s.seq += 1;
    s.report = 0x2b301;
    link.receive(s, now).unwrap();
    assert_eq!(link.outbound(now).0, Some(command(3, HOME_ON)));
    s.seq += 1;
    s.report = 0x3b301;
    s.extra.bits |= 1 << 11;
    link.receive(s, now).unwrap();
    assert!(link.outbound(now).0.is_none());
    let status = link.status(now);
    assert!(status.paused && status.home && !status.pending && !status.failed);
    assert_eq!(status.settings, 19);
}

#[test]
fn command_requires_authorization_and_matching_ack_even_for_same_settings() {
    let now = Instant::now();
    let mut link = Link::default();
    assert!(link.request(0, now).is_err());
    let mut off = Sample {
        flags: 4,
        report: 0x8000,
        ..packet(1)
    };
    link.receive(off, now).unwrap();
    assert!(link.request(16, now).is_err());
    assert!(link.request(RESUME, now).is_err());
    off.seq += 1;
    off.report |= 1;
    link.receive(off, now).unwrap();
    assert!(link.request(34, now).is_err());
    link.request(0, now).unwrap();
    assert!(link.request(16, now).is_err());
    assert_eq!(link.outbound(now).0, Some(command(1, 0)));
    assert_eq!(link.outbound(now).0, None);
    off.seq += 1;
    link.receive(off, now + RETRY).unwrap();
    assert!(link.status(now + RETRY).pending);
    assert_eq!(link.outbound(now + RETRY).0, Some(command(1, 0)));
    off.seq += 1;
    off.report |= 1 << 16;
    link.receive(off, now + RETRY).unwrap();
    let status = link.status(now + RETRY);
    assert!(!status.pending && !status.failed && status.authorized && !status.bound);
    assert_eq!(link.outbound(now + 2 * RETRY).0, None);
    link.request(19, now + 2 * RETRY).unwrap();
    link.request(PAUSE, now + 2 * RETRY).unwrap();
    assert_eq!(link.outbound(now + 2 * RETRY).0, Some(command(3, PAUSE)));
    let expired = now + 2 * RETRY + TIMEOUT;
    assert_eq!(link.outbound(expired).0, None);
    assert!(link.status(expired).failed && !link.status(expired).pending);
}

#[test]
fn pause_cancels_queued_input_and_cannot_be_overridden_by_a_previous_ack() {
    let now = Instant::now();
    let mut link = Link::default();
    link.remap(MAPPING);
    link.receive(packet(1), now).unwrap();
    link.request(18, now).unwrap();
    assert_eq!(link.outbound(now).0, Some(command(1, 18)));
    let mut sample = Sample {
        presses: [0, 1, 0, 0],
        ..packet(2)
    };
    link.receive(sample, now).unwrap();
    link.request(PAUSE, now).unwrap();
    assert_eq!(link.outbound(now), (Some(command(2, PAUSE)), None));
    sample.seq += 1;
    sample.report |= 1 << 16;
    sample.events = 1;
    sample.total = -1257;
    link.receive(sample, now).unwrap();
    assert!(link.status(now).pending);
    assert!(link.outbound(now).1.is_none());
    let paused = Sample {
        flags: 0,
        epoch: 2,
        report: 0x2b203,
        ..packet(4)
    };
    link.receive(paused, now).unwrap();
    let status = link.status(now);
    assert!(status.paused && !status.pending && !status.failed);
    assert!(link.outbound(now).1.is_none());
    link.request(RESUME, now).unwrap();
    assert_eq!(link.outbound(now).0, Some(command(3, RESUME)));
    link.receive(
        Sample {
            seq: 5,
            report: 0x3b203,
            ..paused
        },
        now,
    )
    .unwrap();
    assert!(link.status(now).failed);
}

#[test]
fn first_delta_is_used_without_replaying_lost_focus_stale_or_reconnected_input() {
    let now = Instant::now();
    let shared = Shared::default();
    shared.preferences().capture.settings = 18;
    shared.connect_headset(true, None);
    {
        let mut slot = shared.headset();
        let link = slot.as_mut().unwrap();
        link.receive(packet(1), now).unwrap();
        let mut sample = Sample {
            events: 1,
            total: -1257,
            ..packet(2)
        };
        link.receive(sample, now).unwrap();
        assert_eq!(link.outbound(now).1, Some((Dial::default(), -1257, false)));
        link.remap(MAPPING);
        sample.seq += 1;
        sample.events += 1;
        sample.total -= 1257;
        link.receive(sample, now).unwrap();
        assert_eq!(link.outbound(now).1, Some((MAPPING, -1257, false)));
        assert!(link.outbound(now).1.is_none());
        sample.seq += 1;
        sample.flags |= 0x20;
        sample.presses[1] += 1;
        link.receive(sample, now).unwrap();
        assert_eq!(link.status(now).held, CROWN);
        assert!(link.outbound(now).1.is_none());
        let stale = now + ACTIVE;
        assert_eq!(link.status(stale).held, 0);
        assert!(!link.status(stale).live);
        sample.seq += 1;
        sample.events += 1;
        sample.total -= 1257;
        sample.flags &= !0x20;
        link.receive(sample, stale).unwrap();
        assert!(link.outbound(stale).1.is_none());
        sample.seq += 1;
        sample.presses[1] += 1;
        link.receive(sample, stale).unwrap();
        let focus_lost = Sample {
            epoch: 2,
            flags: 0,
            ..packet(sample.seq + 1)
        };
        link.receive(focus_lost, stale).unwrap();
        assert!(link.outbound(stale).1.is_none());
        assert!(!link.status(stale).focused);
        link.request(0, stale).unwrap();
    }
    shared.connect_headset(false, None);
    assert!(shared.headset().is_none());
    shared.connect_headset(true, None);
    let mut slot = shared.headset();
    let link = slot.as_mut().unwrap();
    assert!(!link.status(now).pending);
    link.receive(packet(1), now).unwrap();
    assert!(link.outbound(now).1.is_none());
    assert!(link.receive(packet(1), now).is_err());
    assert!(
        link.receive(
            Sample {
                report: 0x19203,
                ..packet(2)
            },
            now
        )
        .is_err()
    );
}

#[test]
fn short_press_waits_for_release_and_escape_cancels_a_held_button() {
    let now = Instant::now();
    let mut link = Link::default();
    link.remap(MAPPING);
    link.receive(packet(1), now).unwrap();
    let down = Sample {
        flags: 0x227,
        presses: [0, 1, 0, 0],
        ..packet(2)
    };
    link.receive(down, now).unwrap();
    assert!(link.outbound(now).1.is_none());
    let up = Sample {
        flags: 0x207,
        seq: 3,
        ..down
    };
    link.receive(up, now).unwrap();
    assert_eq!(link.outbound(now).1, Some((MAPPING, 0, true)));
    let tap = Sample {
        seq: 4,
        presses: [0, 2, 0, 0],
        ..up
    };
    link.receive(tap, now).unwrap();
    assert_eq!(link.outbound(now).1, Some((MAPPING, 0, true)));
    assert!(link.receive(Sample { seq: 5, ..up }, now).is_err());
    link.receive(
        Sample {
            seq: 5,
            presses: [0, 3, 0, 0],
            ..down
        },
        now,
    )
    .unwrap();
    link.receive(
        Sample {
            epoch: 2,
            flags: 0,
            report: 0xb203,
            ..packet(6)
        },
        now,
    )
    .unwrap();
    assert!(link.status(now).paused);
    assert_eq!(link.status(now).held, 0);
    assert!(link.outbound(now).1.is_none());
}

#[test]
fn rotation_only_and_saved_but_inactive_keys_never_trigger_a_tap() {
    let now = Instant::now();
    for report in [0x9203, 0x9201, 0x9200, 0xb203, 0x8203] {
        let mut link = Link::default();
        link.remap(MAPPING);
        let s = Sample {
            flags: 5,
            report,
            ..packet(1)
        };
        link.receive(s, now).unwrap();
        link.receive(
            Sample {
                seq: 2,
                events: 1,
                total: 100,
                ..s
            },
            now,
        )
        .unwrap();
        assert_eq!(link.status(now).intercept, 0);
        assert_eq!(
            link.outbound(now).1,
            (report == 0x9203).then_some((MAPPING, 100, false))
        );
    }
}

fn read_change(c: &mut Controls, mask: u8) -> [f32; 5] {
    let wire = c.take().unwrap();
    assert_eq!(&wire[..4], b"CTL1");
    assert_eq!(&wire[4..8], &[mask, 0, 0, 0]);
    std::array::from_fn(|i| f32::from_le_bytes(wire[8 + 4 * i..12 + 4 * i].try_into().unwrap()))
}

#[test]
fn room_only_requires_an_extra_turn_and_reverses_before_opacity_changes() {
    for arms in [false, true] {
        let pass = Passthrough {
            enabled: true,
            arms,
            protect_overlay: true,
            ..Default::default()
        };
        let mut c = Controls::default();
        c.environment(Environment::new(pass, true, true));
        let segment = if arms { 0x40 } else { 0 };
        // Reach 100%, cross into pure, reverse through the full plateau.
        // The 50-tick hysteresis also prevents flicker near the upper edge.
        for (turns, room_only, changed) in [
            (-6000, false, true),
            (-527, false, false),
            (-1, true, true),
            (-5028, true, false),
            (49, true, false),
            (1, false, true),
            (-49, false, false),
            (300, false, false),
            (227, false, false),
        ] {
            c.dial(MAPPING, turns, false);
            if changed {
                let mask = 0x23 | segment | if room_only { 0 } else { 0x80 };
                assert_eq!(&read_change(&mut c, mask)[..2], &[1., 1.]);
            } else if turns == -5028 {
                assert!(c.take().is_none());
            } else {
                assert_eq!(read_change(&mut c, if arms { 3 } else { 2 })[1], 1.);
            }
            assert_eq!(c.room_only(), room_only);
            assert_eq!(c.room_amount(), 1.);
            assert!(!c.arm_only());
        }
        c.dial(MAPPING, -250, false);
        assert_eq!(read_change(&mut c, if arms { 3 } else { 2 })[1], 1.);
        c.dial(MAPPING, 1257, false);
        let amount = read_change(&mut c, 3)[1];
        assert!(amount < 1.);
        if !arms {
            assert_eq!(amount, 1. - 1007. / 5028.);
        }
        c.dial(MAPPING, -1257, false);
        read_change(&mut c, 3);
        c.dial(MAPPING, -1, false);
        assert_eq!(read_change(&mut c, if arms { 3 } else { 2 })[1], 1.);
        assert!(!c.room_only());
    }
}

#[test]
fn room_only_clears_on_toggle_or_preference_change_and_requires_support() {
    let mut pass = Passthrough {
        enabled: true,
        protect_overlay: true,
        ..Default::default()
    };
    let mut c = Controls::default();
    c.environment(Environment::new(pass, true, false));
    c.dial(MAPPING, 0, true);
    read_change(&mut c, 0xa1);
    c.dial(MAPPING, -528, false);
    read_change(&mut c, 0x23);
    c.dial(MAPPING, 0, true);
    assert_eq!(read_change(&mut c, 0xa1)[0], 0.);
    assert!(!c.room_only());
    c.dial(MAPPING, -5028, false);
    read_change(&mut c, 3);
    c.dial(MAPPING, -528, false);
    read_change(&mut c, 0x23);
    pass.protect_overlay = false;
    c.environment(Environment::new(pass, true, false));
    assert_eq!(read_change(&mut c, 2)[1], 1.);
    assert!(!c.room_only());
    c.dial(MAPPING, -5028, false);
    assert!(c.take().is_none());
    pass.protect_overlay = true;
    c.environment(Environment::new(pass, true, false));
    read_change(&mut c, 0xa0);
    c.suspend();
    c.environment(Environment::new(pass, false, false));
    c.dial(MAPPING, -5028, false);
    read_change(&mut c, 3);
    c.dial(MAPPING, -5028, false);
    assert!(c.take().is_none());
    assert!(!c.room_only());
}

#[test]
fn controls_start_in_vr_and_reverse_immediately_at_full_passthrough() {
    let mut c = Controls::default();
    c.dial(
        Dial {
            press: Press::Off,
            ..MAPPING
        },
        0,
        true,
    );
    assert!(c.take().is_none());
    for (turns, amount) in [(-1257, 0.25), (-5028, 1.), (1257, 0.75), (5028, 0.)] {
        c.dial(MAPPING, turns, false);
        let values = read_change(&mut c, 3);
        assert_eq!(values[1], amount);
        assert_eq!(values[0] > 0., amount > 0.);
    }
    c.dial(MAPPING, 0, true);
    assert_eq!(&read_change(&mut c, 3)[..2], &[1., 1.]);
    c.dial(MAPPING, 0, true);
    assert_eq!(read_change(&mut c, 1)[0], 0.);
    c.dial(MAPPING, -1257, false);
    assert_eq!(&read_change(&mut c, 3)[..2], &[1., 0.25]);
    let mapping = Dial {
        rotation: Rotation::Volume,
        ..MAPPING
    };
    c.dial(mapping, -2514, false);
    assert_eq!(read_change(&mut c, 4)[2], 0.5);
    c.dial(mapping, 1257, false);
    assert_eq!(read_change(&mut c, 4)[2], 0.75);
}

#[test]
fn display_brightness_is_socket_local_and_independent_of_video_and_capture() {
    let now = Instant::now();
    let mut link = Link::default();
    let mut s = Sample {
        flags: 4,
        report: 0x8000,
        ..packet(1)
    };
    link.receive(s, now).unwrap();
    assert!(link.display_command(now).is_none());
    assert!(link.set_brightness(50, now).is_err());
    s.seq += 1;
    s.extra.bits |= DISPLAY;
    link.receive(s, now).unwrap();
    let decode = |b: [u8; 28]| {
        assert_eq!(&b[..4], b"CTL1");
        (
            u32::from_le_bytes(b[4..8].try_into().unwrap()),
            f32::from_le_bytes(b[20..24].try_into().unwrap()),
        )
    };
    assert_eq!(decode(link.display_command(now).unwrap()), (0x100, 0.));
    assert!(link.display_command(now).is_none());
    s.seq += 1;
    s.brightness = 151;
    link.receive(s, now).unwrap();
    let report = link.status(now).brightness.unwrap();
    assert!(!report.adb_connected);
    assert!(link.set_brightness(60, now).is_err());
    assert!(link.display_command(now).is_none());
    link.backlight.confirmed = Some(now);
    assert!(link.status(now).brightness.unwrap().adb_connected);
    assert_eq!(report.percent, 51);
    assert!(link.set_brightness(101, now).is_err());
    link.set_brightness(60, now).unwrap();
    // Even the first request goes straight to ADB. The only CTL1 was the subscription.
    assert_eq!(link.backlight.take(now, s), Some(60));
    assert!(link.display_command(now).is_none());
    assert!(link.set_brightness(0, now).is_err());
    assert!(link.set_brightness(10, now + IDLE).is_err());
    s.seq += 1;
    s.extra.bits |= 1 << 31;
    let later = now + Duration::from_secs(5);
    link.receive(s, later).unwrap();
    assert!(!link.status(later).brightness.unwrap().adb_connected);
    assert!(link.set_brightness(60, later).is_err());
}

#[test]
fn brightness_feedback_keeps_xhi2_input_flags_intact() {
    let mut wire = fixture(include_str!("../../../../../protocol/fixtures/xhi2.hex"));
    wire[4] = 180;
    assert!(HeadsetPacket::read(&mut wire.as_slice()).is_err());
    wire[52] |= 0x40;
    let HeadsetPacket::Dial(s) = HeadsetPacket::read(&mut wire.as_slice()).unwrap() else {
        panic!()
    };
    assert_eq!(s.brightness, 180);
    wire[4] = 201;
    assert!(HeadsetPacket::read(&mut wire.as_slice()).is_err());
}

#[test]
fn direct_brightness_needs_adb_and_recent_local_request_only() {
    let mut state = Backlight::default();
    let now = Instant::now();
    let mut s = packet(1);
    s.brightness = 151;
    s.extra.bits |= DISPLAY;
    state.confirmed = Some(now);
    assert_eq!(state.take(now, s), None);
    state.pending = Some((now, 55));
    assert_eq!(state.take(now, s), Some(55));
    assert_eq!(state.take(now, s), None);
    // Legacy writable feedback is also just a readback, never a command.
    s.brightness = 51;
    state.pending = Some((now, 52));
    assert_eq!(state.take(now, s), Some(52));
    state.confirmed = None;
    state.pending = Some((now, 62));
    assert_eq!(state.take(now, s), None);
    state.confirmed = Some(now);
    state.pending = Some((now, 53));
    assert_eq!(state.take(now + Duration::from_secs(3), s), None);
    state.pending = Some((now, 53));
    s.brightness = 0;
    assert_eq!(state.take(now, s), None);
}
