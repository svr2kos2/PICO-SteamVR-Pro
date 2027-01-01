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

#[test]
fn steamvr_scale_is_a_driver_reading_not_a_requested_value() {
    fixture(|mem, _| {
        assert_eq!(mem.steamvr_scale(), None);
        for scale in [0.8f32, 1.0, 1.25] {
            mem.word(TRAILER + 688).store(scale.to_bits(), Release);
            assert_eq!(mem.steamvr_scale(), Some(scale));
        }
        for invalid in [0.0f32, -1.0, f32::NAN, f32::INFINITY] {
            mem.word(TRAILER + 688).store(invalid.to_bits(), Release);
            assert_eq!(mem.steamvr_scale(), None);
        }
    });
}

#[test]
fn encoder_selection_is_latched_across_reconnects() {
    fixture(|mem, mut reader| {
        assert_eq!(mem.encoder_status(), Ok(0));
        mem.set_encoder(2);
        assert_eq!(mem.get(TRAILER + 636), 2);
        mem.word(TRAILER + 640).store(2, Release);
        reader.reset(mem, 200);
        assert_eq!(mem.encoder_status(), Ok(2));
        assert_eq!(mem.get(TRAILER + 636), 2);
        mem.word(TRAILER + 644).store(0x887a0004, Release);
        assert_eq!(mem.encoder_status(), Err(0x887a0004));
        assert_eq!(mem.projection_mode(), 0);
    });
}

#[test]
fn overlay_request_does_not_survive_another_connection() {
    fixture(|mem, mut reader| {
        mem.word(FUSION_SOURCES).store(0x201, Release);
        assert_eq!(mem.get(TRAILER + 624), 0);
        mem.set_overlay(true);
        assert_eq!(mem.get(TRAILER + 624), 1);
        reader.reset(mem, 200);
        assert_eq!(mem.get(TRAILER + 624), 0);
        assert_eq!(mem.fusion_sources(), [1, 2]);
    });
}

#[test]
fn projection_request_and_receipt_are_independent_of_optics_and_socket_reset() {
    fixture(|mem, mut reader| {
        let eyes = [-0.032, 0.032].map(|x| [-1., 1., 1., -1., x, 0., 0., 0., 0., 0., 1.]);
        assert_eq!(mem.get(TRAILER + 628), 0);
        assert_eq!(mem.projection_mode(), 0);
        mem.set_projection_correction(true);
        mem.set_optics(eyes).unwrap();
        assert_eq!(mem.get(TRAILER + 628), 1);
        assert_eq!(mem.projection_mode(), 0);
        for i in 1..=22 {
            mem.word(APPLIED + i * 4)
                .store(mem.get(REQUEST + i * 4), Relaxed);
        }
        mem.word(OWNER).store(67, Relaxed);
        mem.word(APPLIED).store(XRF1, Release);
        mem.word(TRAILER + 632).store(2, Release);
        reader.reset(mem, 200);
        assert_eq!(mem.get(TRAILER + 628), 1);
        assert_eq!(mem.projection_mode(), 2);
        mem.set_overlay(true);
        mem.set_projection_correction(false);
        assert_eq!(mem.get(TRAILER + 624), 1);
        assert_eq!(mem.get(TRAILER + 628), 0);
        assert_eq!(mem.projection_mode(), 2);
        for reply in [1, 3, 0] {
            mem.word(TRAILER + 632).store(reply, Release);
            assert_eq!(mem.projection_mode(), reply);
            assert_eq!(mem.applied_optics(), Some((67, eyes)));
            assert_eq!(mem.set_optics(eyes), Err(Error::OpticsAlreadySet));
        }
    });
}

#[test]
fn fusion_sources_share_one_word_after_the_shutdown_request() {
    fixture(|mem, _| {
        assert_eq!(mem.fusion_sources(), [0, 0]);
        assert_eq!(mem.controller_buttons(), [None, None]);
        mem.word(TRAILER + 684).store(0x8004_8000, Release);
        assert_eq!(mem.controller_buttons(), [Some(0), Some(4)]);
        mem.word(QUIT_PID).store(1234, Release);
        for (word, expected) in [(0xfedc_0201, [1, 2]), (0x0304, [4, 3]), (0x0500, [0, 5])] {
            mem.word(TRAILER + 620).store(word, Release);
            assert_eq!(mem.fusion_sources(), expected);
            assert_eq!(mem.get(QUIT_PID), 1234);
        }
    });
}

#[test]
fn shutdown_requires_the_acknowledged_server() {
    fixture(|mem, _| {
        assert!(!mem.request_shutdown(0));
        mem.word(OWNER).store(67, Relaxed);
        assert!(!mem.request_shutdown(67));
        mem.word(APPLIED).store(XRF1, Release);
        assert!(!mem.request_shutdown(68));
        assert_eq!(mem.get(QUIT_PID), 0);
        assert!(mem.request_shutdown(67));
        assert_eq!(mem.get(QUIT_PID), 67);
    });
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
fn implicit_plane_marker_is_frame_scoped_and_cannot_hide_depth() {
    fixture(|mem, mut reader| {
        assert_eq!(mem.get(AUX_CAP), AUX1);
        mem.word(AUX).store(0x1122_3344, Relaxed);
        mem.word(OPAQUE_SEQ).store(1, Relaxed);
        frame(mem, 2, 101, IDR);
        let opaque = reader.poll(mem, || 102).unwrap().unwrap();
        assert!(matches!(opaque.aux, std::borrow::Cow::Borrowed(_)));
        // Legacy producer leaves a stale marker in the extension.
        frame(mem, 4, 103, DELTA);
        let explicit = reader.poll(mem, || 104).unwrap().unwrap();
        assert_eq!(&explicit.aux[..4], &[0x44, 0x33, 0x22, 0x11]);
        mem.word(OPAQUE_SEQ).store(5, Relaxed);
        mem.word(TRAILER + 224).store(1, Relaxed);
        frame(mem, 6, 105, DELTA);
        assert!(matches!(reader.poll(mem, || 106), Err(Error::InvalidFrame)));
        assert_eq!(mem.get(ACK), 6);
        reader.reset(mem, 107);
        mem.word(TRAILER + 224).store(0, Relaxed);
        mem.word(OPAQUE_SEQ).store(7, Relaxed);
        frame(mem, 8, 108, IDR);
        let again = reader.poll(mem, || 109).unwrap().unwrap();
        assert!(std::ptr::eq(&*opaque.aux, &*again.aux));
        assert_eq!(&again.aux[..4], &[255, 0, 255, 0]);
    });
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
fn narrow_profile_requires_explicit_pvr1_flag_and_exact_geometry() {
    fixture(|mem, _| {
        let c = Config {
            render: [7680, 7104],
            coded: [4448, 2056],
            density: [1000, 250],
            narrow_focus: true,
            eye_tracking: true,
            openvr_gaze: true,
            ..Config::default()
        };
        for invalid in [
            Config {
                narrow_focus: false,
                ..c
            },
            Config {
                coded: [6720, 3112],
                ..c
            },
            Config {
                render: [5088, 4704],
                ..c
            },
            Config {
                openvr_gaze: false,
                ..c
            },
            Config {
                density: [1000, 333],
                ..c
            },
        ] {
            assert!(matches!(
                Reader::new(mem, invalid, 100),
                Err(Error::InvalidConfig)
            ));
        }
        Reader::new(mem, c, 100).unwrap();
        assert_eq!(mem.get(VIDEO + 28), 7);
        assert_eq!((mem.get(VIDEO + 8), mem.get(VIDEO + 12)), (4448, 2056));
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
            mem.word(176).store(u32::from(mode == 2), Relaxed);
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
fn previous_pose_is_an_atomic_companion_of_the_next_vid4_pose() {
    fixture(|mem, mut reader| {
        mem.word(VIDEO + 28).store(11, Relaxed);
        mem.publish_pose(12, POSE, 100, 123456).unwrap();
        assert_eq!(mem.wide(PREVIOUS_POSE + 8), 0);
        let mut next = POSE;
        next[0] = 0.1;
        mem.publish_pose(13, next, 111, 155555).unwrap();
        assert_eq!(mem.wide(PREVIOUS_POSE), 100);
        assert_eq!(mem.wide(PREVIOUS_POSE + 8), 12);
        assert_eq!(mem.get(PREVIOUS_POSE + 16), POSE[0].to_bits());
        assert_eq!(mem.wide(PREVIOUS_POSE + 48), 123456);
        mem.publish_pose(15, next, 135, 200000).unwrap();
        assert_eq!(mem.wide(PREVIOUS_POSE + 8), 0);
        mem.publish_pose(16, next, 146, 201000).unwrap();
        reader.reset(mem, 150);
        assert_eq!(mem.wide(PREVIOUS_POSE + 8), 0);
    });
}

#[test]
fn aadt_configuration_and_frame_focus_use_the_same_tier() {
    let key: &[u8] = &[0, 0, 1, 103, 1, 0, 0, 1, 104, 1, 0, 0, 1, 101, 1];
    let pair = [key, key, &(key.len() as u32).to_le_bytes()].concat();
    for render in AadtProfile::SIZES {
        let p = AadtProfile::new(render).unwrap();
        let center = (0..u32::from(render))
            .find(|&x| p.valid_focus([x; 2]))
            .unwrap();
        for square in [true, false] {
            fixture(|mem, _| {
                let layout = p.layout(square);
                let [width, height] = p.coded(square).map(u32::from);
                let cfg = Config {
                    legend_plus: true,
                    eye_tracking: true,
                    openvr_gaze: true,
                    render: [render.into(); 2],
                    coded: [width, height],
                    density: [1000, layout.outer.into()],
                    ..Config::default()
                };
                for invalid in [
                    Config {
                        render: [render.into(), u32::from(render) - 8],
                        ..cfg
                    },
                    Config {
                        density: [1000, 1000 - u32::from(layout.outer)],
                        ..cfg
                    },
                    Config {
                        coded: [width, height + 64],
                        ..cfg
                    },
                ] {
                    assert!(matches!(
                        Reader::new(mem, invalid, 100),
                        Err(Error::InvalidConfig)
                    ));
                }
                let mut reader = Reader::new(mem, cfg, 100).unwrap();
                assert_eq!(mem.get(VIDEO), u32::from(render));
                assert_eq!(mem.get(VIDEO + 20), u32::from(layout.outer));
                for (i, (mode, ns, y, valid)) in [
                    (0, 0, center, true),
                    (2, 1, center, true),
                    (1, 0, center, true),
                    (0, 1, center, true),
                    (1, 1, center, false),
                    (2, 0, center, false),
                    (3, 1, center, false),
                    (2, 1, center + 1, false),
                ]
                .into_iter()
                .enumerate()
                {
                    frame(mem, 2 * (i as u32 + 1), 101, &pair);
                    mem.word(200).store(mode, Relaxed);
                    mem.word(176).store(ns, Relaxed);
                    mem.word(68).store(width, Relaxed);
                    mem.word(72).store(height, Relaxed);
                    for offset in [184, 188, RIGHT] {
                        mem.word(offset).store(center, Relaxed);
                    }
                    mem.word(RIGHT + 4).store(y, Relaxed);
                    if valid {
                        let picture = reader.poll(mem, || 102).unwrap().unwrap();
                        assert!(picture.keyframe);
                        assert_eq!(picture.quad_mode, mode);
                    } else {
                        assert!(matches!(reader.poll(mem, || 102), Err(Error::InvalidFrame)));
                    }
                }
            });
        }
    }
}

#[test]
fn live_changes_gate_frames_by_config_id_and_keep_tracking() {
    const I: &[u8] = &[0, 0, 1, 103, 1, 0, 0, 1, 104, 1, 0, 0, 1, 101, 1];
    const P: &[u8] = &[0, 0, 1, 65, 1];
    fixture(|mem, _| {
        // These two square profiles have identical coded dimensions, but
        // different colour grids and incompatible focus coordinates.
        let mut reader = Reader::new(
            mem,
            Config {
                legend_plus: true,
                eye_tracking: true,
                openvr_gaze: true,
                render: [2592; 2],
                coded: [1344; 2],
                density: [1000, 600],
                ..Config::default()
            },
            100,
        )
        .unwrap();
        let publish = |seq, id, center, eye: &[u8]| {
            let pair = [eye, eye, &(eye.len() as u32).to_le_bytes()].concat();
            frame(mem, seq, 105, &pair);
            mem.word(FRAME_CONFIG).store(id, Relaxed);
            for offset in [68, 72] {
                mem.word(offset).store(1344, Relaxed);
            }
            for offset in [184, 188, RIGHT, RIGHT + 4] {
                mem.word(offset).store(center, Relaxed);
            }
        };
        assert!(reader.request_video(mem, 3120, 300, 1, Codec::Avc).is_err());
        mem.word(VIDEO_CAP).store(1, Release);
        assert!(reader.request_video(mem, 3120, 300, 5, Codec::Avc).is_err());
        assert!(
            reader
                .request_video(mem, 3120, 300, 1, Codec::Hevc)
                .is_err()
        );
        assert!(reader.request_video(mem, 3120, 19, 1, Codec::Avc).is_err());
        assert!(reader.request_video(mem, 3121, 300, 1, Codec::Avc).is_err());
        reader.request_video(mem, 3120, 300, 1, Codec::Avc).unwrap();
        assert!(reader.request_video(mem, 5184, 200, 1, Codec::Avc).is_err());
        assert_eq!(
            (
                mem.get(VIDEO_REQUEST),
                mem.get(VIDEO_RENDER),
                mem.get(VIDEO_MBPS)
            ),
            (1, 3120, 300)
        );
        assert_eq!(reader.video_reply(mem), None);
        publish(2, 0, 1296, I);
        assert!(reader.poll(mem, || 106).unwrap().is_some());
        mem.word(VIDEO_REPLY).store(1, Release);
        publish(4, 1, 1550, I);
        // The producer posted the reply just after our last reply check.
        assert!(reader.poll(mem, || 106).unwrap().is_none());
        assert_eq!(mem.get(ACK), 2);
        assert_eq!(reader.video_reply(mem), Some(Ok(())));
        assert!(reader.poll(mem, || 106).unwrap().unwrap().keyframe);
        // A bitrate-only receipt keeps the current prediction chain.
        reader.request_video(mem, 3120, 20, 1, Codec::Avc).unwrap();
        mem.word(VIDEO_REPLY).store(2, Release);
        assert_eq!(reader.video_reply(mem), Some(Ok(())));
        publish(6, 2, 1550, P);
        assert!(!reader.poll(mem, || 106).unwrap().unwrap().keyframe);
        reader
            .request_video(mem, 5184, 1000, 1, Codec::Avc)
            .unwrap();
        mem.word(VIDEO_ERROR).store(0x80004005, Relaxed);
        mem.word(VIDEO_REPLY).store(3, Release);
        assert_eq!(reader.video_reply(mem), Some(Err(0x80004005)));
        publish(8, 2, 1550, P);
        assert!(reader.poll(mem, || 106).unwrap().is_some());
        mem.publish_pose(99, POSE, 104, 51).unwrap();
        mem.write_gaze(302, [0., 0., 0., 1.], 104);
        publish(10, 2, 1550, I);
        reader.resume_video(mem, 105);
        assert_eq!((mem.wide(16), mem.wide(152), mem.get(ACK)), (99, 302, 10));
        for (seq, id, eye, deliver) in [(12, 2, P, false), (14, 0, I, false), (16, 2, I, true)] {
            publish(seq, id, 1550, eye);
            assert_eq!(reader.poll(mem, || 106).unwrap().is_some(), deliver);
        }
        // No canvas change. Each encoder restart must still begin with two IDRs.
        mem.word(VIDEO_CAP).store(3, Release);
        assert!(
            reader
                .request_video(mem, 3120, 300, 2, Codec::Hevc)
                .is_err()
        );
        assert!(reader.request_video(mem, 3120, 300, 1, Codec::Av1).is_err());
        mem.word(VIDEO_CAP).store(7, Release);
        let av1_key: &[u8] = &[10, 4, 0, 0, 0, 0, 50, 2, 16, 0];
        let av1_pred: &[u8] = &[50, 3, 48, 0, 0];
        for (seq, id, codec, preset, predicted, key) in [
            (18, 4, Codec::Hevc, 1, DELTA, IDR),
            (22, 5, Codec::Hevc, 5, DELTA, IDR),
            (26, 6, Codec::Av1, 3, av1_pred, av1_key),
            (30, 7, Codec::Avc, 3, P, I),
        ] {
            reader.request_video(mem, 3120, 300, preset, codec).unwrap();
            assert_eq!(mem.get(VIDEO_PRESET), u32::from(preset));
            assert_eq!(mem.get(VIDEO_CODEC), codec as u32);
            mem.word(VIDEO_ERROR).store(0, Relaxed);
            mem.word(VIDEO_REPLY).store(id, Release);
            assert_eq!(reader.video_reply(mem), Some(Ok(())));
            publish(seq, id, 1550, predicted);
            assert!(reader.poll(mem, || 106).unwrap().is_none());
            publish(seq + 2, id, 1550, key);
            assert!(reader.poll(mem, || 106).unwrap().unwrap().keyframe);
        }
    });
}

#[test]
fn vid4_initial_encoder_parameters_match_pvr1() {
    fixture(|mem, _| {
        for (aadt_codec, flags) in [(Codec::Avc, 11), (Codec::Hevc, 27), (Codec::Av1, 43)] {
            for preset in [1, 3, 5] {
                let config = Config {
                    legend_plus: true,
                    eye_tracking: true,
                    openvr_gaze: true,
                    render: [5184; 2],
                    coded: [2176, 3136],
                    density: [1000, 400],
                    aadt_codec,
                    preset,
                    ..Config::default()
                };
                let reader = Reader::new(mem, config, 100).unwrap();
                assert_eq!(reader.aadt.unwrap().codec, aadt_codec);
                assert_eq!((mem.get(VIDEO + 24), mem.get(VIDEO + 28)), (preset, flags));
            }
        }
    });
}

#[test]
fn stereo_avc_recovers_only_on_a_complete_pair_of_keyframes() {
    const I: &[u8] = &[0, 0, 1, 103, 1, 0, 0, 1, 104, 1, 0, 0, 1, 101, 1];
    const P: &[u8] = &[0, 0, 1, 65, 1];
    for height in [3136, 2176] {
        fixture(|mem, _| {
            let config = Config {
                legend_plus: true,
                eye_tracking: true,
                openvr_gaze: true,
                render: [5184; 2],
                coded: [2176, height],
                density: [1000, 400],
                preset: 1,
                mbps: 600,
                fps: 90,
                ..Config::default()
            };
            for coded in [[2160, height], [2176, 2160], [2176, 3088]] {
                assert!(matches!(
                    Reader::new(mem, Config { coded, ..config }, 100),
                    Err(Error::InvalidConfig)
                ));
            }
            let mut reader = Reader::new(mem, config, 100).unwrap();
            assert_eq!(mem.get(VIDEO + 8), 2176);
            assert_eq!(mem.get(VIDEO + 12), height);
            for (seq, left, right, deliver) in [
                (2, I, P, false),
                (4, I, I, true),
                (6, P, P, true),
                (10, P, I, false),
                (12, P, P, false),
                (14, I, I, true),
            ] {
                let data = [left, right, &(left.len() as u32).to_le_bytes()].concat();
                frame(mem, seq, 101, &data);
                mem.word(68).store(2176, Relaxed);
                mem.word(72).store(height, Relaxed);
                for offset in [184, 188, RIGHT, RIGHT + 4] {
                    mem.word(offset).store(2602, Relaxed);
                }
                assert_eq!(reader.poll(mem, || 102).unwrap().is_some(), deliver);
                assert_eq!(mem.get(ACK), seq);
            }
        });
    }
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

/// Run: cargo test --release -p psvrp-channel bench_aux_snapshot -- --ignored --nocapture
/// Includes slot snapshot, ACK and FRM9 serialization. Excludes producer,
/// networking and video decoding. No machine-dependent timing assertion.
#[test]
#[ignore = "offline release microbenchmark"]
fn bench_aux_snapshot() {
    use std::time::Instant;
    fixture(|mem, mut reader| {
        for at in (AUX..AUX + AUX_BYTES).step_by(4) {
            mem.word(at).store(0x00ff_00ff, Relaxed);
        }
        let mut seq = 0;
        let mut canonical = None;
        let mut wire = Vec::new();
        for implicit in [false, true, true, false] {
            let mut samples = Vec::new();
            for i in 0..110 {
                seq += 2;
                mem.word(OPAQUE_SEQ)
                    .store(if implicit { seq - 1 } else { 0 }, Relaxed);
                frame(mem, seq, 101, IDR);
                wire.clear();
                let start = Instant::now();
                let f = reader.poll(mem, || 102).unwrap().unwrap();
                let packet = psvrp_protocol::Frame {
                    id: 1,
                    pose: psvrp_protocol::Pose {
                        id: f.pose_id,
                        sample_ns: 1,
                        values: f.pose,
                    },
                    pc_us: 0,
                    encode_us: 0,
                    focus_ns: 0,
                    focus: [f.left, f.right],
                    opacity: 256,
                    flags: 0,
                    aux: f.aux,
                    hevc: f.hevc,
                };
                packet.write(&mut wire).unwrap();
                drop(packet);
                let ns = start.elapsed().as_nanos();
                assert_eq!(canonical.get_or_insert_with(|| wire.clone()), &wire);
                if i >= 10 {
                    samples.push(ns);
                }
            }
            samples.sort_unstable();
            println!(
                "implicit={implicit} snapshot+FRM9 median={} ns p95={} ns",
                samples[49], samples[94]
            );
        }
    });
}
