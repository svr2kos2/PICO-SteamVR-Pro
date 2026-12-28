//! Read the saved Windows Space Calibrator profile. This does not query
//! the driver and cannot establish whether the offset is currently applied.
use super::{Rigid, rooms::ID};
use serde::Deserialize;
use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::System::Registry::{
        HKEY_CURRENT_USER_LOCAL_SETTINGS, KEY_QUERY_VALUE, REG_SZ, RegCloseKey, RegOpenKeyExW,
        RegQueryValueExW,
    },
    core::w,
};

const REFERENCE: &str = "psvrp_pro";
const TARGET: &str = "lighthouse";
const HMD: &str = "PSVRP-PRO-HMD-1";

pub(super) fn read_saved() -> Option<Rigid> {
    // One bounded query. RegQueryValueExW preserves an unterminated REG_SZ,
    // allowing us to reject a partial write instead of repairing its suffix.
    let mut data = vec![0u16; 64 * 1024];
    let mut bytes = std::mem::size_of_val(data.as_slice()) as u32;
    let mut kind = 0;
    let mut key = null_mut();
    // SAFETY: both names are static UTF-16 strings. The buffer is writable
    // for the supplied byte count. Only a successfully opened key is closed.
    let status = unsafe {
        if RegOpenKeyExW(
            HKEY_CURRENT_USER_LOCAL_SETTINGS,
            w!(r"Software\OpenVR-SpaceCalibrator"),
            0,
            KEY_QUERY_VALUE,
            &mut key,
        ) != 0
        {
            return None;
        }
        let result = RegQueryValueExW(
            key,
            w!("Config"),
            null(),
            &mut kind,
            data.as_mut_ptr().cast(),
            &mut bytes,
        );
        RegCloseKey(key);
        result
    };
    if status != 0 {
        return None;
    }
    decode(kind, bytes as usize, &data)
}

fn decode(kind: u32, bytes: usize, data: &[u16]) -> Option<Rigid> {
    if kind != REG_SZ || !bytes.is_multiple_of(2) {
        return None;
    }
    let text = data.get(..bytes / 2)?.strip_suffix(&[0])?;
    if text.contains(&0) {
        return None;
    }
    parse(&String::from_utf16(text).ok()?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Device {
    tracking_system: String,
    serial: String,
    #[serde(rename = "model")]
    _model: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Relative {
    x: f64,
    y: f64,
    z: f64,
    roll: f64,
    yaw: f64,
    pitch: f64,
}

#[derive(Deserialize)]
struct Profile {
    reference_tracking_system: String,
    target_tracking_system: String,
    reference_device: Device,
    target_device: Device,
    x: f64,
    y: f64,
    z: f64,
    roll: f64,
    yaw: f64,
    pitch: f64,
    scale: f64,
    autostart_continuous_calibration: bool,
    require_trigger_press_to_apply: bool,
    relative_pos_calibrated: bool,
    lock_relative_position: bool,
    quash_target_in_continuous: bool,
    relative_transform: Relative,
    continuous_calibration_target_offset_x: f64,
    continuous_calibration_target_offset_y: f64,
    continuous_calibration_target_offset_z: f64,
    #[serde(flatten)]
    other: std::collections::BTreeMap<String, serde_json::Value>,
}

impl Profile {
    fn matches(&self) -> bool {
        self.reference_tracking_system == REFERENCE && self.target_tracking_system == TARGET
    }

    fn fixed(&self) -> bool {
        let r = &self.relative_transform;
        // The target serial identifies a calibration sample. The overlay
        // applies the saved offset to the whole target tracking system.
        self.reference_device.tracking_system == REFERENCE
            && self.reference_device.serial == HMD
            && self.target_device.tracking_system == TARGET
            && !self.target_device.serial.trim().is_empty()
            && self.target_device.serial != HMD
            && self.target_device.serial != "PSVRP-LH-ORIGIN-1"
            && self.scale == 1.
            && !self.autostart_continuous_calibration
            && !self.require_trigger_press_to_apply
            && !self.relative_pos_calibrated
            && !self.lock_relative_position
            && !self.quash_target_in_continuous
            && [r.x, r.y, r.z, r.roll, r.yaw, r.pitch] == [0.; 6]
            && [
                self.continuous_calibration_target_offset_x,
                self.continuous_calibration_target_offset_y,
                self.continuous_calibration_target_offset_z,
            ] == [0.; 3]
            // Reject unknown transform fields rather than silently dropping
            // a per-device correction from a different profile format.
            && self.other.iter().all(|(field, value)| match field.as_str() {
                "alignment_params" => value.is_object(),
                "calibration_speed" | "jitter_threshold" | "max_relative_error_threshold" => value.is_number(),
                "static_calibration" | "ignore_outliers" => value.is_boolean(),
                _ => false,
            })
    }
}

fn parse(text: &str) -> Option<Rigid> {
    let rows: Vec<Profile> = serde_json::from_str(text).ok()?;
    // Configuration.cpp loads array element zero. Do not select an inactive
    // profile from a later position or choose between ambiguous matches.
    let (p, others) = rows.split_first()?;
    if !p.matches() || others.iter().any(Profile::matches) || !p.fixed() {
        return None;
    }
    // VRRotationQuat converts the saved Euler vector (roll,yaw,pitch) from
    // degrees and composes Z * Y * X. VRTranslationVec converts cm to m.
    // The driver left-multiplies this P_from_L, with no inversion or axis flip.
    let (sx, cx) = p.pitch.to_radians().sin_cos();
    let (sy, cy) = p.yaw.to_radians().sin_cos();
    let (sz, cz) = p.roll.to_radians().sin_cos();
    #[rustfmt::skip]
    let offset = Rigid([
        cz*cy, cz*sy*sx - sz*cx, cz*sy*cx + sz*sx, p.x * 0.01,
        sz*cy, sz*sy*sx + cz*cx, sz*sy*cx - cz*sx, p.y * 0.01,
          -sy,            cy*sx,            cy*cx, p.z * 0.01,
    ]);
    let (metres, degrees) = offset.distance(ID);
    (offset.valid() && (metres > 0.001 || degrees > 0.05)).then_some(offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use windows_sys::Win32::System::Registry::REG_BINARY;

    fn row() -> Value {
        json!({
            "reference_tracking_system": "psvrp_pro",
            "target_tracking_system": "lighthouse",
            "reference_device": {
                "tracking_system": "psvrp_pro", "serial": "PSVRP-PRO-HMD-1", "model":"PSVRP Pro HMD"
            },
            "target_device": {
                "tracking_system": "lighthouse", "serial": "LHR-TEST", "model": "Knuckles Left"
            },
            "roll": 90, "yaw": 30, "pitch": -90, "x": 100, "y": -200, "z": 50, "scale": 1,
            "relative_transform": {"roll":0, "yaw":0, "pitch":0, "x":0, "y":0, "z":0},
            "autostart_continuous_calibration": false, "static_calibration": false,
            "lock_relative_position": false, "relative_pos_calibrated": false,
            "quash_target_in_continuous": false, "require_trigger_press_to_apply": false,
            "continuous_calibration_target_offset_x": 0,
            "continuous_calibration_target_offset_y": 0,
            "continuous_calibration_target_offset_z": 0
        })
    }

    fn single(row: &Value) -> Option<Rigid> {
        parse(&json!([row]).to_string())
    }

    #[test]
    fn degrees_zyx_and_centimetres_left_multiply() {
        let actual = single(&row()).unwrap();
        let c = 3f64.sqrt() / 2.;
        let expected = Rigid([0., 0., -1., 1., c, -0.5, 0., -2., -0.5, -c, 0., 0.5]);
        let (m, deg) = actual.distance(expected);
        assert!(m < 1e-12 && deg < 1e-10);
        let mut tracker = row();
        tracker["target_device"]["serial"] = json!("LHR-OTHER");
        tracker["target_device"]["model"] = json!("Tracker");
        assert_eq!(single(&tracker), Some(actual));
    }

    #[test]
    fn require_selected_unambiguous_profile_and_reference_hmd() {
        for path in [
            "/reference_tracking_system",
            "/target_tracking_system",
            "/reference_device/tracking_system",
            "/reference_device/serial",
            "/target_device/tracking_system",
            "/target_device/serial",
        ] {
            let mut p = row();
            *p.pointer_mut(path).unwrap() = json!("");
            assert!(single(&p).is_none(), "{path}");
        }
        let mut wrong = row();
        wrong["reference_tracking_system"] = json!("pico");
        assert!(parse(&json!([wrong, row()]).to_string()).is_none());
        assert!(parse(&json!([row(), row()]).to_string()).is_none());
        assert!(parse(&json!([row(), wrong]).to_string()).is_some());
    }

    #[test]
    fn reject_nonrigid_relative_and_live_only_settings() {
        for (field, value) in [
            ("scale", json!(1.00001)),
            ("x", json!(1e10)),
            ("yaw", json!("30")),
            ("autostart_continuous_calibration", json!(true)),
            ("require_trigger_press_to_apply", json!(true)),
            ("relative_pos_calibrated", json!(true)),
            ("lock_relative_position", json!(true)),
            ("quash_target_in_continuous", json!(true)),
            ("continuous_calibration_target_offset_x", json!(-0.01)),
            ("continuous_calibration_target_offset_y", json!(0.01)),
            ("continuous_calibration_target_offset_z", json!(0.01)),
            ("device_offsets", json!({"LHR-TEST": [1,2,3]})),
        ] {
            let mut p = row();
            p[field] = value;
            assert!(single(&p).is_none(), "{field}");
        }
        for field in ["x", "y", "z", "roll", "yaw", "pitch"] {
            let mut p = row();
            p["relative_transform"][field] = json!(0.1);
            assert!(single(&p).is_none(), "{field}");
        }
    }

    #[test]
    fn same_identity_guard_as_virtual_origin() {
        let mut p = row();
        for field in ["x", "y", "z", "roll", "yaw", "pitch"] {
            p[field] = json!(0);
        }
        assert!(single(&p).is_none());
        p["x"] = json!(0.1);
        p["yaw"] = json!(0.05);
        assert!(single(&p).is_none());
        p["yaw"] = json!(0.051);
        assert!(single(&p).is_some());
        p["yaw"] = json!(0);
        p["x"] = json!(0.101);
        assert!(single(&p).is_some());
    }

    #[test]
    fn reject_bad_registry_type_utf16_and_incomplete_values() {
        let text = json!([row()]).to_string();
        let mut data: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let n = data.len() * 2;
        assert!(decode(REG_SZ, n, &data).is_some());
        assert!(decode(REG_BINARY, n, &data).is_none());
        for size in [0, n - 2, n - 1, n + 2] {
            assert!(decode(REG_SZ, size, &data).is_none());
        }
        data[12] = 0xd800;
        assert!(decode(REG_SZ, n, &data).is_none());
        data[12] = 0;
        assert!(decode(REG_SZ, n, &data).is_none());
        for malformed in ["[]", "{}", "null", &text[..text.len() - 1]] {
            assert!(parse(malformed).is_none());
        }
    }

    #[test]
    #[ignore = "reads the current user's saved profile without opening SteamVR"]
    fn saved_registry_smoke() {
        if let Some(offset) = read_saved() {
            let (_, degrees) = offset.distance(ID);
            let [x, y, z] = [offset.0[3], offset.0[7], offset.0[11]];
            println!("valid=true translation_m=[{x:.9}, {y:.9}, {z:.9}] angle_deg={degrees:.9}");
        } else {
            println!("valid=false");
        }
    }
}
