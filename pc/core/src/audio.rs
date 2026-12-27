//! Audio preferences and endpoint selection. A preference is not a recording
//! permission. Only use the system default when explicitly configured.
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[repr(u8)]
pub enum MicSource {
    #[default]
    Unprocessed = 0,
    VoiceCommunication = 1,
    VoiceRecognition = 2,
    Mic = 3,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Audio {
    pub downlink: bool,
    pub uplink: bool,
    pub device_id: Option<String>,
    pub output_id: Option<String>,
    #[serde(default)]
    pub mic_source: MicSource,
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            downlink: true,
            uplink: false,
            device_id: None,
            output_id: None,
            mic_source: MicSource::default(),
        }
    }
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct Endpoint {
    pub id: String,
    pub name: String,
    pub adapter: String,
    pub container: String,
    pub capture: bool,
}

const PICO: &str = "PicoStreamingMicrophone";
const CABLES: [&str; 7] = [
    "Steam Streaming Microphone",
    "VB-Audio Virtual Cable",
    "Virtual Audio Cable",
    "VB-Audio Cable A",
    "VB-Audio Cable B",
    "VB-Audio Cable C",
    "VB-Audio Cable D",
];

/// Only advertise unambiguous routes. Physical microphones are never targets.
pub fn choices(all: &[Endpoint]) -> Vec<Device> {
    let unique_label = |e: &Endpoint| {
        all.iter()
            .filter(|x| x.capture == e.capture && x.name == e.name)
            .count()
            == 1
    };
    let mut result = Vec::new();
    for e in all
        .iter()
        .filter(|e| e.capture && !e.name.trim().is_empty() && !e.id.is_empty() && unique_label(e))
    {
        if e.adapter == PICO {
            if all
                .iter()
                .filter(|x| x.capture && x.adapter == PICO)
                .count()
                != 1
            {
                continue;
            }
        } else {
            if !CABLES.contains(&e.adapter.as_str()) || e.container.is_empty() {
                continue;
            }
            let matches = |x: &&Endpoint| x.adapter == e.adapter && x.container == e.container;
            let mut writers = all.iter().filter(matches).filter(|x| !x.capture);
            if all.iter().filter(matches).filter(|x| x.capture).count() != 1
                || !writers.next().is_some_and(unique_label)
                || writers.next().is_some()
            {
                continue;
            }
        }
        result.push(Device {
            id: e.id.clone(),
            name: e.name.clone(),
        });
    }
    result.sort_by(|a, b| a.name.cmp(&b.name));
    result
}

impl Audio {
    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(data) => serde_json::from_slice(&data).map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }
    pub fn update(
        &mut self,
        next: Self,
        devices: &[Device],
        outputs: &[Device],
        path: &Path,
    ) -> Result<(), &'static str> {
        if let Some(id) = &next.output_id
            && (next.output_id != self.output_id || (next.downlink && !self.downlink))
            && !outputs.iter().any(|d| d.id == *id)
        {
            return Err("所选播放设备不可用，请重新检测或选择设备。");
        }
        let available = next
            .device_id
            .as_ref()
            .is_some_and(|id| devices.iter().any(|d| d.id == *id));
        // A lost microphone must not prevent toggling playback or disabling
        // an existing preference. A *new* route always requires a live match.
        if !available
            && ((next.device_id != self.device_id && next.device_id.is_some())
                || (next.uplink && (!self.uplink || next.device_id != self.device_id)))
        {
            return Err("未找到唯一可用的虚拟麦克风，请重新检测或选择设备。");
        }
        if *self == next {
            return Ok(());
        }
        crate::settings::persist(&next, path).map_err(|_| "无法保存音频设置，请检查配置目录。")?;
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn endpoint(id: &str, adapter: &str, capture: bool) -> Endpoint {
        Endpoint {
            id: id.to_string(),
            name: id.to_string(),
            adapter: adapter.to_string(),
            container: "one".into(),
            capture,
        }
    }
    #[test]
    fn virtual_devices_must_be_unique_and_match_the_same_adapter() {
        let mic = endpoint("mic", PICO, true);
        let cable = endpoint("line", CABLES[1], true);
        let writer = endpoint("speaker", CABLES[1], false);
        let mut all = vec![mic, cable, endpoint("physical", "unrelated", true)];
        assert_eq!(choices(&all).len(), 1);
        let mut wrong = writer.clone();
        wrong.container = "two".into();
        all.push(wrong);
        assert_eq!(choices(&all).len(), 1);
        all.pop();
        all.push(writer.clone());
        assert_eq!(choices(&all).len(), 2);
        all.push(writer);
        all.push(endpoint("other", PICO, true));
        assert!(choices(&all).is_empty());
    }
    #[test]
    fn missing_mic_does_not_block_playback_and_never_reroutes() {
        let path =
            std::env::temp_dir().join(format!("psvrp-audio-test-{}.json", std::process::id()));
        assert!(!path.exists());
        let mut settings = Audio::load(&path).unwrap();
        assert!(!settings.uplink);
        let next = Audio {
            uplink: true,
            device_id: Some("mic".into()),
            ..settings.clone()
        };
        assert!(settings.update(next.clone(), &[], &[], &path).is_err());
        assert!(!path.exists());
        let devices = choices(&[endpoint("mic", PICO, true)]);
        settings.update(next, &devices, &[], &path).unwrap();
        settings
            .update(
                Audio {
                    downlink: false,
                    ..settings.clone()
                },
                &[],
                &[],
                &path,
            )
            .unwrap();
        assert_eq!(Audio::load(&path).unwrap(), settings);
        assert_eq!(settings.device_id.as_deref(), Some("mic"));
        settings.update(Audio::default(), &[], &[], &path).unwrap();
        assert!(!settings.uplink);
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn legacy_preferences_and_missing_output_are_independent() {
        let mut saved: Audio =
            serde_json::from_str(r#"{"downlink":true,"uplink":false,"device_id":null}"#).unwrap();
        assert_eq!(saved, Audio::default());
        let file = std::env::temp_dir().join(format!("psvrp-route-{}.json", std::process::id()));
        let new = Audio {
            output_id: Some("speakers".into()),
            mic_source: MicSource::VoiceRecognition,
            ..saved.clone()
        };
        assert!(saved.update(new.clone(), &[], &[], &file).is_err());
        let speakers = Device {
            id: "speakers".into(),
            name: "USB DAC".into(),
        };
        saved.update(new, &[], &[speakers], &file).unwrap();
        let disabled = Audio {
            downlink: false,
            ..saved.clone()
        };
        saved.update(disabled, &[], &[], &file).unwrap();
        let loaded = Audio::load(&file).unwrap();
        assert_eq!(loaded.output_id.as_deref(), Some("speakers"));
        assert_eq!(loaded.mic_source, MicSource::VoiceRecognition);
        assert!(
            saved
                .update(
                    Audio {
                        downlink: true,
                        ..saved.clone()
                    },
                    &[],
                    &[],
                    &file
                )
                .is_err()
        );
        fs::remove_file(file).unwrap();
    }
}
