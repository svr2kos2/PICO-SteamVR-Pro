//! Persistent panel settings. The worker also applies video changes during streaming.
use psvrp_protocol::{AadtProfile, Codec, VideoLayout};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

pub fn persist(value: &impl Serialize, path: &Path) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let temp = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut out = fs::File::create_new(&temp)?;
    let result = (|| {
        out.write_all(&serde_json::to_vec_pretty(value)?)?;
        out.sync_all()?;
        drop(out);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Rotation {
    #[default]
    Passthrough,
    Volume,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Press {
    #[default]
    Off,
    PassthroughToggle,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Dial {
    pub rotation: Rotation,
    pub press: Press,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub settings: u8,
    pub home: bool,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Passthrough {
    pub enabled: bool,
    pub arms: bool,
    pub protect_overlay: bool,
    #[serde(default)]
    pub projection_correction: bool,
    #[serde(default)]
    pub vrchat_osc: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub share_inputs: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_wireless_adb: bool,
    #[serde(default)]
    pub openxr_rotation: bool,
    #[serde(default)]
    pub private_steamvr: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen_interface: Option<ListenInterface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fusion_preset: Option<String>,
    #[serde(default)]
    pub alignment: bool,
    #[serde(default)]
    pub dial: Dial,
    #[serde(default)]
    pub capture: Capture,
    #[serde(default)]
    pub passthrough: Passthrough,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListenInterface {
    pub id: String,
    pub name: String,
}

impl Preferences {
    pub fn fusion_preset(&self) -> &str {
        self.fusion_preset.as_deref().unwrap_or("off")
    }

    pub fn select_fusion(&mut self, preset: String) {
        self.fusion_preset = Some(preset);
    }

    pub fn load(path: &Path) -> Self {
        match fs::read(path).and_then(|bytes| {
            let mut json: serde_json::Value = serde_json::from_slice(&bytes)?;
            // Retired mappings must not silently activate a different control.
            let retired = matches!(
                json.pointer("/dial/rotation").and_then(|v| v.as_str()),
                Some("brightness" | "headset_brightness")
            );
            if retired {
                json["dial"]["rotation"] = "passthrough".into();
            }
            let mut saved: Self = serde_json::from_value(json)?;
            if saved.capture.settings > 31 {
                saved.capture = Capture::default();
            } else if retired {
                saved.capture.settings &= !16;
            }
            Ok(saved)
        }) {
            Ok(saved) => saved,
            Err(err) => {
                if err.kind() != io::ErrorKind::NotFound {
                    eprintln!("cannot load preferences, using defaults: {err}");
                }
                Self::default()
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[repr(u32)]
pub enum Encoder {
    #[default]
    Auto = 0,
    Nvenc = 1,
    Amf = 2,
}

impl Encoder {
    pub fn failure(self, hr: u32) -> io::Error {
        let name = match self {
            Self::Auto => "自动选择编码器",
            Self::Nvenc => "NVIDIA NVENC",
            Self::Amf => "AMD AMF",
        };
        let hint = match hr {
            0x887a0002 => "未找到匹配的显卡，请改为自动选择或检查显卡驱动",
            0x8007007e | 0x8007007f => "未找到可用的硬件编码运行库，请更新显卡驱动",
            _ => "请降低画质或码率，切换 AVC / HEVC，或在画面设置中更换编码器",
        };
        io::Error::other(format!("{name}启动失败（0x{hr:08X}）。{hint}。"))
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Video {
    pub quad_views: bool,
    pub sync_steamvr_resolution: bool,
    pub encoder: Encoder,
    pub render_size: u16,
    pub codec: Codec,
    pub preset: u16,
    pub mbps: u16,
}

fn default_render_size() -> u16 {
    VideoLayout::LEGEND_PLUS.render_width
}

impl Default for Video {
    fn default() -> Self {
        Self {
            quad_views: false,
            sync_steamvr_resolution: true,
            encoder: Encoder::Auto,
            render_size: default_render_size(),
            codec: Codec::Avc,
            preset: 1,
            mbps: 600,
        }
    }
}

impl Video {
    pub fn load(path: &Path) -> io::Result<Self> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        Self::decode(&bytes)
    }

    fn decode(bytes: &[u8]) -> io::Result<Self> {
        let video: Self = serde_json::from_slice(bytes)?;
        video.layout()?;
        Ok(video)
    }

    pub fn layout(&self) -> io::Result<VideoLayout> {
        // Keep the benchmark canvas fixed for the entire process, including
        // reconnects. It is not a panel mode or a persisted setting.
        static SQUARE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
            std::env::var_os("PSVRP_TEST_AADT_SQUARE").as_deref() == Some(std::ffi::OsStr::new("1"))
        });
        let layout = AadtProfile::new(self.render_size)?
            .with_codec(self.codec)
            .layout(*SQUARE);
        if !(20..=1000).contains(&self.mbps)
            || !matches!(self.preset, 1 | 3 | 5)
            || (self.codec.planar() && (self.render_size > 3120 || *SQUARE))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "VID4 需要匹配画质档位的 AADT 参数、P1/P3/P5 和 20–1000 Mbps。",
            ));
        }
        Ok(layout)
    }

    #[cfg(windows)]
    pub fn config(&self) -> io::Result<psvrp_channel::Config> {
        let v = self.layout()?;
        let h = v.hello()?;
        Ok(psvrp_channel::Config {
            aadt_codec: v.codec,
            render: [v.render_width.into(), v.render_height.into()],
            coded: [h.width.into(), h.height.into()],
            density: [v.inner.into(), v.outer.into()],
            preset: self.preset.into(),
            mbps: self.mbps.into(),
            fps: h.fps.into(),
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_rotations_release_only_rotation_and_keep_other_preferences() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("psvrp-rotation-{}.json", std::process::id()));
        for rotation in ["brightness", "headset_brightness"] {
            let dial = serde_json::json!({"rotation":rotation, "press":"passthrough_toggle"});
            assert!(serde_json::from_value::<Dial>(dial.clone()).is_err());
            let settings = serde_json::json!({
                "dial":dial, "capture":{"settings":31, "home":true}, "share_inputs":true
            });
            fs::write(&path, serde_json::to_vec(&settings)?)?;
            let saved = Preferences::load(&path);
            assert!(saved.share_inputs && saved.capture.home);
            assert_eq!(saved.capture.settings, 15);
            assert_eq!(saved.dial.rotation, Rotation::Passthrough);
            assert_eq!(saved.dial.press, Press::PassthroughToggle);
        }
        fs::remove_file(path)
    }

    #[test]
    fn aadt_is_the_default_and_roundtrips() -> io::Result<()> {
        let v = Video::default();
        let layout = v.layout()?;
        assert_eq!((v.mbps, v.preset), (600, 1));
        assert_eq!((layout.render_width, layout.render_height), (5184, 5184));
        assert_eq!((layout.inner, layout.outer), (1000, 400));
        assert_eq!(Video::decode(&serde_json::to_vec(&v)?)?, v);
        let expected_height = if std::env::var("PSVRP_TEST_AADT_SQUARE").as_deref() == Ok("1") {
            2176
        } else {
            3136
        };
        let hello = layout.hello()?;
        assert_eq!((hello.width, hello.height), (2176, expected_height));
        #[cfg(windows)]
        {
            let config = v.config()?;
            assert_eq!(config.render, [5184, 5184]);
            assert_eq!(config.coded, [2176, u32::from(expected_height)]);
            assert_eq!(config.density, [1000, 400]);
            assert_eq!((config.preset, config.mbps, config.fps), (1, 600, 90));
        }
        Ok(())
    }

    #[test]
    fn hardware_preference_is_strict_and_independent_of_video_layout() -> io::Result<()> {
        let base = Video::default();
        let mut saved = serde_json::to_value(base)?;
        for name in ["amf", "nvenc", "auto"] {
            saved["encoder"] = name.into();
            let v = Video::decode(&serde_json::to_vec(&saved)?)?;
            assert_eq!(v.layout()?, base.layout()?);
            assert_eq!(serde_json::to_value(v)?, saved);
        }
        saved["encoder"] = "unknown".into();
        assert!(Video::decode(&serde_json::to_vec(&saved)?).is_err());
        Ok(())
    }

    #[test]
    fn every_quality_setting_roundtrips_and_matches_the_driver() -> io::Result<()> {
        for render_size in AadtProfile::SIZES {
            let outer = if render_size < 3000 { 60 } else { 40 };
            let video = Video {
                render_size,
                mbps: 451,
                ..Video::default()
            };
            assert_eq!(Video::decode(&serde_json::to_vec(&video)?)?, video);
            let layout = video.layout()?;
            let quad = Video {
                quad_views: true,
                ..video
            };
            assert_eq!(Video::decode(&serde_json::to_vec(&quad)?)?, quad);
            assert_eq!(quad.layout()?, layout);
            assert_eq!(
                (layout.render_width, layout.render_height),
                (render_size, render_size)
            );
            assert_eq!(layout.outer, outer * 10);
            #[cfg(windows)]
            {
                let config = video.config()?;
                let hello = layout.hello()?;
                assert_eq!(config.coded, [hello.width, hello.height].map(u32::from));
                assert_eq!(config.render, [u32::from(render_size); 2]);
                assert_eq!(config.density, [1000, u32::from(outer) * 10]);
                assert_eq!(config.mbps, 451);
            }
        }
        Ok(())
    }

    #[test]
    fn all_encoder_choices_roundtrip_without_changing_the_eye_canvas() -> io::Result<()> {
        for codec in [Codec::Avc, Codec::Hevc, Codec::Av1] {
            for preset in [1, 3, 5] {
                let v = Video {
                    codec,
                    preset,
                    ..Video::default()
                };
                assert_eq!(Video::decode(&serde_json::to_vec(&v)?)?, v);
                assert_eq!(v.layout()?.hello()?, Video::default().layout()?.hello()?);
                assert_eq!(v.layout()?.codec, codec);
                #[cfg(windows)]
                {
                    let cfg = v.config()?;
                    assert_eq!((cfg.aadt_codec, cfg.preset), (codec, u32::from(preset)));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn panel_rejects_unsupported_video_parameters() {
        let v = Video::default();
        for mbps in [20, 500, 600, 1000] {
            assert!(Video { mbps, ..v }.layout().is_ok());
        }
        for invalid in [
            Video {
                render_size: 5183,
                ..v
            },
            Video { preset: 2, ..v },
            Video { preset: 7, ..v },
            Video { mbps: 19, ..v },
            Video { mbps: 1001, ..v },
        ] {
            assert!(invalid.layout().is_err());
        }
    }
}
