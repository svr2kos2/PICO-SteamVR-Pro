use super::*;

const POSE: [f32; 8] = [0.0, 1.2, 0.0, 0.0, 0.0, 0.0, 1.0, 0.064];
// Synthetic headers and payload bytes, not decodable video.
const IDR: &[u8] = &[
    0, 0, 0, 1, 64, 1, 2, 0, 0, 1, 66, 1, 2, 0, 0, 1, 68, 1, 2, 0, 0, 0, 1, 40, 1, 0x91,
];
const DELTA: &[u8] = &[0, 0, 1, 2, 1, 0x92];

fn fixture(run: impl FnOnce(Shared<'_>, Reader)) {
    let mut words = vec![0u32; USED / 4];
    // SAFETY: aligned backing store outlives the test. All writes are made
    // through the test's sole Shared handle.
    let mem = unsafe { Shared::from_ptr(words.as_mut_ptr()) };
    let reader = Reader::new(mem, Config::default(), 100).unwrap();
    run(mem, reader);
}

fn frame(mem: Shared<'_>, seq: u32, tick: u32, data: &[u8]) {
    mem.word(FRAME_SEQ).store(seq.wrapping_sub(1), Release);
    for (at, value) in [(68, 3840), (72, 1776), (76, data.len() as u32), (88, tick)] {
        mem.word(at).store(value, Relaxed);
    }
    for (i, value) in POSE.iter().enumerate() {
        mem.word(96 + 4 * i).store(value.to_bits(), Relaxed);
    }
    for (i, chunk) in data.chunks(4).enumerate() {
        let mut word = [0; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        mem.word(HEVC + 4 * i)
            .store(u32::from_le_bytes(word), Relaxed);
    }
    mem.word(80).store(1, Relaxed);
    mem.word(FRAME_SEQ).store(seq, Release);
}

#[test]
fn startup_optics_publish_once_and_require_a_valid_receipt() {
    fixture(|mem, _| {
        let eyes = [-0.032, 0.032].map(|x| [-1., 1., 1., -1., x, 0., 0., 0., 0., 0., 1.]);
        let mut invalid = eyes;
        invalid[0][0] = f32::NAN;
        assert_eq!(mem.set_optics(invalid), Err(Error::InvalidOptics));
        assert_eq!(mem.get(REQUEST), 0);
        mem.set_optics(eyes).unwrap();
        assert_eq!(mem.set_optics(eyes), Err(Error::OpticsAlreadySet));
        assert_eq!(mem.applied_optics(), None);
        mem.word(APPLIED).store(XRF1, Release);
        assert_eq!(mem.applied_optics(), None);
        for i in 1..=22 {
            mem.word(APPLIED + i * 4)
                .store(mem.get(REQUEST + i * 4), Relaxed);
        }
        assert_eq!(mem.applied_optics(), None);
        mem.word(OWNER).store(67, Relaxed);
        assert_eq!(mem.applied_optics(), Some((67, eyes)));
    })
}

#[test]
fn pose_is_validated_before_publication() {
    fixture(|mem, _| {
        let id = 0x12345678_87654321;
        let qpc = 0x2222aaaa_bbbb0001;
        mem.publish_pose(id, POSE, 101, qpc).unwrap();
        assert_eq!(mem.get(POSE_SEQ), 2);
        assert_eq!(mem.wide(8), 101);
        assert_eq!(mem.wide(16), id);
        assert_eq!(mem.wide(ARRIVAL), qpc);
        for (i, value) in POSE.iter().enumerate() {
            assert_eq!(f32::from_bits(mem.get(24 + 4 * i)), *value);
        }
        for (index, invalid) in [(0, f32::NAN), (1, f32::INFINITY), (6, 0.0), (7, 0.15)] {
            let mut pose = POSE;
            pose[index] = invalid;
            assert_eq!(mem.publish_pose(2, pose, 150, 10), Err(Error::InvalidPose));
        }
        assert_eq!(mem.get(POSE_SEQ), 2);
        assert_eq!(mem.wide(16), id);
    })
}

#[test]
fn negotiated_geometry_gaze_and_reset() {
    fixture(|mem, _| {
        let cfg = Config {
            render: [1920, 1776],
            coded: [1920, 888],
            density: [1000, 333],
            preset: 3,
            eye_tracking: true,
            ..Config::default()
        };
        let mut reader = Reader::new(mem, cfg, 100).unwrap();
        assert_eq!(mem.get(VIDEO + 8), 1920);
        assert_eq!(mem.get(VIDEO + 20), 333);
        assert_eq!(mem.get(VIDEO + 24), 3);
        assert_eq!(mem.get(VIDEO + 28), 1);
        let ns = 0x0102_0304_0506_0708;
        mem.write_gaze(ns, [0., 0.6, 0., 0.8], 999);
        assert_eq!(mem.get(144), 2);
        assert_eq!(mem.get(148), 999);
        assert_eq!(mem.wide(152), ns);
        assert_eq!(f32::from_bits(mem.get(164)), 0.6);
        frame(mem, 2, 101, IDR);
        assert!(matches!(reader.poll(mem, || 102), Err(Error::InvalidFrame)));
        frame(mem, 4, 103, IDR);
        mem.word(68).store(1920, Relaxed);
        mem.word(72).store(888, Relaxed);
        assert!(reader.poll(mem, || 104).unwrap().is_some());
        reader.reset(mem, 105);
        assert_eq!(mem.wide(152), 0);
    })
}
#[test]
fn supersampled_render_and_capped_atlas_are_independent() {
    fixture(|mem, _| {
        for (render, density, coded) in [
            ([4800, 4440], [870, 410], [5040, 2328]),
            ([7680, 7104], [1000, 1000], [7680, 3552]),
            ([7680, 7104], [750, 250], [5760, 2664]),
        ] {
            let cfg = Config {
                render,
                density,
                coded,
                ..Config::default()
            };
            Reader::new(mem, cfg, 101).unwrap();
            assert_eq!(mem.get(VIDEO), render[0]);
            assert_eq!(mem.get(VIDEO + 12), coded[1]);
            let invalid = Config {
                coded: [coded[0] + 16, coded[1]],
                ..cfg
            };
            assert!(matches!(
                Reader::new(mem, invalid, 101),
                Err(Error::InvalidConfig)
            ));
        }
    })
}
#[test]
fn refuses_invalid_profile() {
    fixture(|mem, _| {
        for config in [
            Config {
                openvr_gaze: true,
                ..Config::default()
            },
            Config {
                mbps: 0,
                ..Config::default()
            },
            Config {
                fps: 77,
                ..Config::default()
            },
            Config {
                tan_half: f32::NAN,
                ..Config::default()
            },
        ] {
            assert!(matches!(
                Reader::new(mem, config, 101),
                Err(Error::InvalidConfig)
            ));
        }
    });
}

#[test]
fn annex_b_requires_complete_parameter_sets_before_idr() {
    assert_eq!(random_access(IDR), Ok(true));
    assert_eq!(random_access(DELTA), Ok(false));
    assert_eq!(random_access(&IDR[7..]), Ok(false)); // no VPS
    assert_eq!(random_access(&IDR[..19]), Err(Error::InvalidAccessUnit)); // no VCL
    for invalid in [
        &[][..],
        &[1, 2, 3, 4],
        &[0, 0, 1, 38],
        &[0, 0, 1, 38, 0, 1],
        &[0, 0, 1, 0x80, 1, 1],
    ] {
        assert_eq!(random_access(invalid), Err(Error::InvalidAccessUnit));
    }
}

#[test]
fn quad_mode_tracks_the_current_picture_and_stereo_fallback() {
    fixture(|mem, mut reader| {
        for (seq, mode) in [(2, 0), (4, 2), (6, 1), (8, 0)] {
            mem.word(200).store(mode, Relaxed);
            frame(mem, seq, 100, IDR);
            let picture = reader.poll(mem, || 100).unwrap().unwrap();
            assert_eq!(picture.quad_mode, mode);
        }
    });
}

#[test]
fn invalid_frames_are_acknowledged_and_invalidate_the_decoder() {
    fixture(|mem, mut reader| {
        frame(mem, 2, 100, IDR);
        assert!(reader.poll(mem, || 100).unwrap().is_some());
        let mut seq = 2;
        for (field, value) in [
            (68, 1),
            (72, 0),
            (76, 0),
            (76, MAX_HEVC as u32 + 1),
            (184, 1),
            (RIGHT, 3000),
            (FLAGS, 4),
            (TRAILER + 224, 2),
        ] {
            seq += 2;
            frame(mem, seq, 101, IDR);
            mem.word(field).store(value, Relaxed);
            assert!(matches!(reader.poll(mem, || 101), Err(Error::InvalidFrame)));
            assert_eq!(mem.get(ACK), seq);
            mem.word(field).store(0, Relaxed);
        }
        frame(mem, seq + 2, 101, DELTA);
        assert!(reader.poll(mem, || 101).unwrap().is_none());
        frame(mem, seq + 4, 101, b"bad");
        assert!(matches!(
            reader.poll(mem, || 101),
            Err(Error::InvalidAccessUnit)
        ));
        assert_eq!(mem.get(ACK), seq + 4);
        frame(mem, seq + 6, 101, IDR);
        mem.word(96).store(f32::NAN.to_bits(), Relaxed);
        assert!(matches!(reader.poll(mem, || 101), Err(Error::InvalidPose)));
        assert_eq!(mem.get(ACK), seq + 6);
    })
}

#[test]
fn holds_the_gate_on_startup_gap_stale_or_future_ticks() {
    fixture(|mem, mut reader| {
        for (seq, tick, now, data, deliver) in [
            (2, 100, 100, DELTA, false),
            (4, 100, 350, IDR, true),
            (6, 110, 355, DELTA, true),
            (10, 120, 360, DELTA, false),
            (12, 100, 351, IDR, false),
            (14, 200, 365, DELTA, false),
            (16, 99, 101, IDR, false),
            (18, 102, 101, IDR, false),
            (20, 101, 101, IDR, true),
        ] {
            frame(mem, seq, tick, data);
            assert_eq!(reader.poll(mem, || now).unwrap().is_some(), deliver);
            assert_eq!(mem.get(ACK), seq);
            assert!(reader.poll(mem, || now).unwrap().is_none());
        }
    })
}

#[test]
fn reset_discards_ready_and_in_flight_frames_without_acknowledging_odd_sequences() {
    fixture(|mem, mut reader| {
        mem.publish_pose(1, POSE, 101, 20).unwrap();
        frame(mem, 2, 102, IDR);
        reader.reset(mem, 102);
        assert_eq!(mem.get(REQUEST_IDR), 1);
        assert_eq!(mem.get(ACK), 2);
        assert_eq!(mem.wide(8), 0);
        assert!(reader.poll(mem, || 103).unwrap().is_none());

        mem.word(FRAME_SEQ).store(3, Release);
        reader.reset(mem, 104);
        assert!(reader.poll(mem, || 104).unwrap().is_none());
        assert_eq!(mem.get(ACK), 2);
        frame(mem, 4, 104, IDR);
        assert!(reader.poll(mem, || 104).unwrap().is_none());
        assert_eq!(mem.get(ACK), 4);
        frame(mem, 6, 105, DELTA);
        assert!(reader.poll(mem, || 105).unwrap().is_none());
        frame(mem, 8, 106, IDR);
        assert!(reader.poll(mem, || 106).unwrap().is_some());
    })
}

#[test]
fn sequence_rollover_is_not_a_gap() {
    fixture(|mem, mut reader| {
        frame(mem, u32::MAX - 1, 100, IDR);
        assert!(reader.poll(mem, || 100).unwrap().is_some());
        frame(mem, 0, 101, DELTA);
        assert!(reader.poll(mem, || 101).unwrap().is_some());
        assert_eq!(mem.get(ACK), 0);
    })
}
