//! Scalar values for custom v2 avatar parameters. Use the same calibrated
//! tracking keys as the native route, including its wink and smoothing state.

/// The caller validates the v2 path and removes any bit or sign suffix.
pub(super) fn channel(name: &str, blob: &[u8; 102]) -> Option<f32> {
    let key = |i: usize| f32::from(blob[i]) / 255.;
    let pair = |i: usize| (key(i) + key(i + 1)) * 0.5;
    let lips = |i: usize| (pair(i) + pair(i + 2)) * 0.5;
    // Bilateral keys are right first. A relaxed open eye is 75% on this
    // scale, leaving the top quarter for widening.
    let lid = |side: usize| (1. - key(8 + side)) * 0.75 + key(16 + side) * 0.25;
    let smile = |side: usize| {
        let pull = 0.8 * key(70 + side) + 0.2 * key(72 + side);
        pull - key(74 + side).max(key(76 + side))
    };
    Some(match name {
        // The avatar expects positive right and up. In/out are eye-relative.
        "EyeRightX" => key(0) - key(1),
        "EyeLeftX" => key(5) - key(4),
        "EyeY" => ((key(2) - key(3)) + (key(6) - key(7))) * 0.5,
        "EyeLidRight" => lid(0),
        "EyeLidLeft" => lid(1),
        "EyeSquintRight" => key(14),
        "EyeSquintLeft" => key(15),
        "BrowPinchRight" => key(18),
        "BrowPinchLeft" => key(19),
        "CheekPuffSuckRight" => key(32) - key(34),
        "CheekPuffSuckLeft" => key(33) - key(35),
        "JawOpen" => key(36),
        "JawX" => key(37) - key(38),
        "JawZ" => key(39) - key(40),
        "MouthClosed" => key(43),
        "LipSuckUpper" => pair(44),
        "LipSuckLower" => pair(46),
        "LipFunnel" => lips(50),
        "LipPucker" => lips(54),
        "MouthUpperUp" => pair(58),
        "NoseSneer" => pair(62),
        "MouthLowerDown" => pair(64),
        "MouthX" => ((key(66) + key(68)) - (key(67) + key(69))) * 0.5,
        "SmileSadRight" => smile(0),
        "SmileSadLeft" => smile(1),
        "MouthRaiserLower" => key(81),
        "TongueOut" => key(86),
        // PICO reports extension only. Its directional keys stay neutral.
        "TongueX" => key(89) - key(90),
        "TongueY" => key(87) - key(88),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaze_uses_avatar_axes_and_lids_preserve_winks() {
        let mut k = [0; 102];
        assert_eq!(channel("EyeLidLeft", &k), Some(0.75));
        k[..10].copy_from_slice(&[255, 0, 0, 255, 0, 255, 0, 255, 0, 255]);
        k[16] = 255;
        assert_eq!(channel("EyeRightX", &k), Some(1.));
        assert_eq!(channel("EyeLeftX", &k), Some(1.));
        assert_eq!(channel("EyeY", &k), Some(-1.));
        assert_eq!(channel("EyeLidLeft", &k), Some(0.));
        assert_eq!(channel("EyeLidRight", &k), Some(1.));
        k[..8].copy_from_slice(&[0, 255, 255, 0, 255, 0, 0, 0]);
        assert_eq!(channel("EyeLeftX", &k), Some(-1.));
        assert_eq!(channel("EyeRightX", &k), Some(-1.));
        assert_eq!(channel("EyeY", &k), Some(0.5));
    }

    #[test]
    fn preserves_sides_and_averages_only_the_requested_pair() {
        let mut k = [0; 102];
        for i in [14, 19, 58, 62, 63] {
            k[i] = 255;
        }
        assert_eq!(channel("EyeSquintRight", &k), Some(1.));
        assert_eq!(channel("EyeSquintLeft", &k), Some(0.));
        assert_eq!(channel("BrowPinchRight", &k), Some(0.));
        assert_eq!(channel("BrowPinchLeft", &k), Some(1.));
        assert_eq!(channel("MouthUpperUp", &k), Some(0.5));
        assert_eq!(channel("NoseSneer", &k), Some(1.));
        assert_eq!(channel("MouthLowerDown", &k), Some(0.));
        k[65] = 255;
        assert_eq!(channel("MouthLowerDown", &k), Some(0.5));
    }

    #[test]
    fn preserves_signed_values_and_does_not_add_expression_gain() {
        let mut k = [0; 102];
        k[70..78].copy_from_slice(&[255, 0, 0, 255, 0, 153, 51, 51]);
        assert!((channel("SmileSadRight", &k).unwrap() - 0.6).abs() < 1e-6);
        assert!((channel("SmileSadLeft", &k).unwrap() + 0.4).abs() < 1e-6);
        for i in [32, 36, 38, 39, 43, 44, 47, 50, 54, 66, 81, 86] {
            k[i] = 255;
        }
        for (name, expected) in [
            ("CheekPuffSuckRight", 1.),
            ("CheekPuffSuckLeft", 0.),
            ("JawOpen", 1.),
            ("JawX", -1.),
            ("JawZ", 1.),
            ("MouthClosed", 1.),
            ("MouthX", 0.5),
            ("MouthRaiserLower", 1.),
            ("LipSuckUpper", 0.5),
            ("LipSuckLower", 0.5),
            ("LipFunnel", 0.25),
            ("LipPucker", 0.25),
            ("TongueOut", 1.),
            ("TongueX", 0.),
            ("TongueY", 0.),
        ] {
            assert_eq!(channel(name, &k), Some(expected), "{name}");
        }
        for name in ["EyeTrackingActive", "v2/JawOpen", "LipFunnel1", "Tail"] {
            assert_eq!(channel(name, &k), None);
        }
    }
}
