//! Keep live expression samples out of the regular status snapshot.
use super::{Payload, Request, Status, send};
use crate::lifecycle::Core;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Report {
    pub(super) settings: Settings,
    state: State,
    upper: bool,
    lower: bool,
    gaze: bool,
    route: Route,
    eye_active: Option<bool>,
    face_active: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parameter_count: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Off,
    Disconnected,
    NotNegotiated,
    Waiting,
    Permission,
    Unsupported,
    Unfocused,
    Lost,
    Tracking,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Route {
    None,
    Waiting,
    Native,
    Parameters,
    Eyes,
    External,
    Error,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Output {
    Vrchat,
    Paused,
    External,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    enabled: bool,
    output: Output,
    direct_gaze: bool,
    gain_x: u16,
    gain_up: u16,
    gain_down: u16,
    pitch_offset: i16,
    yaw_offset: i16,
    jaw_gain: u16,
    smile_gain: u16,
    wink_latch: bool,
    smoothing_ms: u16,
}

impl Settings {
    pub(super) fn valid(&self) -> bool {
        [
            self.gain_x,
            self.gain_up,
            self.gain_down,
            self.jaw_gain,
            self.smile_gain,
        ]
        .iter()
        .all(|&v| v <= 300)
            && self.pitch_offset.unsigned_abs() <= 300
            && self.yaw_offset.unsigned_abs() <= 300
            && self.smoothing_ms <= 100
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    blob: Vec<u8>,
    pitch: f32,
    yaw: f32,
}

impl Payload for Preview {
    fn valid(&self) -> bool {
        matches!(self.blob.len(), 0 | 102) && self.pitch.is_finite() && self.yaw.is_finite()
    }
}

#[tauri::command]
pub async fn set_face(core: tauri::State<'_, Core>, settings: Settings) -> Result<Status, String> {
    if !settings.valid() {
        return Err("面部追踪设置超出支持范围。".into());
    }
    send(core.pid(false)?, Request::SetFace(settings)).await
}

#[tauri::command]
pub async fn face_preview(core: tauri::State<'_, Core>) -> Result<Preview, String> {
    send(core.pid(false)?, Request::FacePreview).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};

    #[test]
    fn face_settings_round_trip_and_bounds() {
        let mut params = json!({
            "enabled":true, "output":"vrchat", "direct_gaze":false,
            "gain_x":100, "gain_up":0, "gain_down":300, "pitch_offset":-300,
            "yaw_offset":300, "jaw_gain":150, "smile_gain":100,
            "wink_latch":true, "smoothing_ms":100
        });
        for (output, route) in [
            ("vrchat", "native"),
            ("vrchat", "parameters"),
            ("vrchat", "eyes"),
            ("paused", "none"),
            ("external", "external"),
        ] {
            params["output"] = json!(output);
            let report = json!({
                "settings":params, "state":"tracking", "route":route,
                "upper":true, "lower":true, "gaze":true,
                "eye_active":true, "face_active":false
            });
            let parsed: Report = from_value(report.clone()).unwrap();
            assert_eq!(to_value(&parsed).unwrap(), report);
            assert!(parsed.settings.valid());
            let mut request = params.clone();
            request["op"] = json!("set_face");
            assert_eq!(
                to_value(Request::SetFace(parsed.settings)).unwrap(),
                request
            );
        }
        for (field, value) in [
            ("gain_x", 301),
            ("pitch_offset", -301),
            ("yaw_offset", -32768),
            ("smile_gain", 301),
            ("smoothing_ms", 101),
        ] {
            let mut edited = params.clone();
            edited[field] = json!(value);
            assert!(!from_value::<Settings>(edited).unwrap().valid());
        }
        params["destination"] = json!("another-host");
        assert!(from_value::<Settings>(params).is_err());
    }

    #[test]
    fn preview_accepts_only_empty_or_complete_byte_samples() {
        assert_eq!(
            to_value(Request::FacePreview).unwrap(),
            json!({"op":"face_preview"})
        );
        tauri::async_runtime::block_on(async {
            for (n, weight, valid) in [
                (0, 0, true),
                (102, 255, true),
                (101, 1, false),
                (102, 256, false),
            ] {
                let response =
                    json!({"ok":true,"status":{"blob":vec![weight;n],"pitch":0.0,"yaw":0.0}});
                let line = format!("{response}\n");
                let result = super::super::response::<Preview>(line.as_bytes()).await;
                assert_eq!(result.is_ok(), valid);
            }
        });
    }
}
