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
    Brightness,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Press {
    #[default]
    Off,
    PassthroughToggle,
}

/// Keep "enabled" for older panels. Actual input is gated by Capture.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Dial {
    pub enabled: bool,
    pub rotation: Rotation,
    pub press: Press,
}

impl Default for Dial {
    fn default() -> Self {
        Self {
            enabled: true,
            rotation: Rotation::default(),
            press: Press::default(),
        }
    }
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
    #[serde(default)]
    pub index_fusion: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fusion_preset: Option<String>,
    #[serde(default)]
    pub alignment: bool,
    #[serde(default)]
    pub dial: Dial,
    /// None allows one-time migration from a previously configured APK.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<Capture>,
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
        self.fusion_preset
            .as_deref()
            .unwrap_or(if self.index_fusion { "auto" } else { "off" })
    }

    pub fn select_fusion(&mut self, preset: String) {
        self.index_fusion = preset != "off";
        self.fusion_preset = Some(preset);
    }

    pub fn load(path: &Path) -> Self {
        match fs::read(path).and_then(|bytes| {
            // VRS now follows the headset capability. Ignore either legacy
            // value without discarding sharing preferences or rewriting on load.
            let mut stored: serde_json::Value = serde_json::from_slice(&bytes)?;
            if let Some(fields) = stored.as_object_mut() {
                fields.remove("peripheral_vrs");
            }
            let mut saved: Self = serde_json::from_value(stored)?;
            saved.dial.enabled = true;
            if saved.capture.is_some_and(|c| c.settings > 31) {
                saved.capture = Some(Capture::default());
            }
            // Retain a previously selected family even if its resources are
            // missing now. Falling back to auto could claim another device.
            saved.index_fusion = saved.fusion_preset() != "off";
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
    /// Retained for IPC and video-v1.json compatibility.
    pub scale: u16,
    pub foveated: bool,
    #[serde(default)]
    pub quad_views: bool,
    #[serde(default = "default_steamvr_sync")]
    pub sync_steamvr_resolution: bool,
    #[serde(default)]
    pub encoder: Encoder,
    #[serde(default)]
    pub legend_plus: bool,
    /// Per-eye VID4 reference side. Older AADT saves only had the top tier.
    #[serde(default = "default_render_size")]
    pub render_size: u16,
    pub outer: u16,
    pub inner: u16,
    #[serde(default)]
    pub codec: Codec,
    pub preset: u16,
    pub mbps: u16,
}

fn default_steamvr_sync() -> bool {
    true
}

fn default_render_size() -> u16 {
    VideoLayout::LEGEND_PLUS.render_width
}

impl Default for Video {
    fn default() -> Self {
        Self {
            scale: 200,
            foveated: true,
            quad_views: false,
            sync_steamvr_resolution: true,
            encoder: Encoder::Auto,
            legend_plus: true,
            render_size: default_render_size(),
            outer: 40,
            inner: 100,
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
        // Discard retired fields only on disk, leaving the IPC schema strict.
        let mut stored: serde_json::Value = serde_json::from_slice(bytes)?;
        if let Some(fields) = stored.as_object_mut() {
            fields.remove("eye_tracking");
            fields.remove("openvr_gaze");
            fields.remove("quad_rules");
            fields.remove("narrow_focus");
        }
        let mut video: Self = serde_json::from_value(stored)?;
        if !video.legend_plus {
            // Keep the user's total link budget when upgrading older HEVC
            // profiles. This conversion never writes back on startup.
            if !(10..=500).contains(&video.mbps) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid legacy bitrate",
                ));
            }
            video = Self {
                mbps: video.mbps.max(20),
                ..Self::default()
            };
        }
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
        let expected = Self {
            render_size: self.render_size,
            outer: layout.outer / 10,
            // Quad Views changes the OpenXR source, never the VID4 layout.
            quad_views: self.quad_views,
            sync_steamvr_resolution: self.sync_steamvr_resolution,
            encoder: self.encoder,
            mbps: self.mbps,
            codec: self.codec,
            preset: self.preset,
            ..Self::default()
        };
        if !(20..=1000).contains(&self.mbps)
            || !matches!(self.preset, 1 | 3 | 5)
            || (self.codec.planar() && (self.render_size > 3120 || *SQUARE))
            || *self != expected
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
            eye_tracking: true,
            openvr_gaze: true,
            narrow_focus: v.narrow_focus,
            legend_plus: v.legend_plus,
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
    fn legacy_dial_off_keeps_the_mapping_without_claiming_keys() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("psvrp-dial-{}.json", std::process::id()));
        let raw = br#"{"share_inputs":true,"dial":{"enabled":false,"rotation":"volume","press":"passthrough_toggle"}}"#;
        fs::write(&path, raw)?;
        let p = Preferences::load(&path);
        assert!(p.share_inputs && p.dial.enabled);
        assert_eq!(p.dial.rotation, Rotation::Volume);
        assert_eq!(p.dial.press, Press::PassthroughToggle);
        assert_eq!(p.capture, None);
        assert_eq!(p.passthrough, Passthrough::default());
        assert_eq!(fs::read(&path)?, raw);
        fs::remove_file(path)
    }

    #[test]
    fn legacy_passthrough_settings_keep_all_choices_with_correction_off() -> io::Result<()> {
        let old = br#"{"share_inputs":true,"passthrough":{"enabled":true,"arms":true,"protect_overlay":true}}"#;
        let p: Preferences = serde_json::from_slice(old)?;
        assert!(p.share_inputs && p.passthrough.enabled && p.passthrough.arms);
        assert!(p.passthrough.protect_overlay && !p.passthrough.projection_correction);
        assert!(!p.passthrough.vrchat_osc);
        Ok(())
    }

    #[test]
    fn old_fusion_switch_and_saved_family_survive_reload() -> io::Result<()> {
        let dir =
            std::env::temp_dir().join(format!("psvrp-fusion-settings-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let path = dir.join("settings-v1.json");
        for (enabled, preset) in [(false, "off"), (true, "auto")] {
            let old =
                serde_json::json!({"share_inputs":true,"index_fusion":enabled,"alignment":true});
            let bytes = serde_json::to_vec(&old)?;
            fs::write(&path, &bytes)?;
            let mut saved = Preferences::load(&path);
            assert_eq!(saved.fusion_preset(), preset);
            assert_eq!(saved.index_fusion, enabled);
            assert_eq!(fs::read(&path)?, bytes);
            saved.select_fusion("fixture_pad".into());
            persist(&saved, &path)?;
            let reloaded = Preferences::load(&path);
            assert_eq!(reloaded.fusion_preset(), "fixture_pad");
            assert!(reloaded.index_fusion && reloaded.share_inputs && reloaded.alignment);
        }
        for (preset, enabled) in [("off", false), ("auto", true), ("fixture_pad", true)] {
            let settings = serde_json::json!({"share_inputs":true,"index_fusion":!enabled,"fusion_preset":preset});
            fs::write(&path, serde_json::to_vec(&settings)?)?;
            assert_eq!(Preferences::load(&path).index_fusion, enabled);
        }
        fs::remove_file(path)?;
        fs::remove_dir(dir)
    }

    #[test]
    fn aadt_is_the_default_and_roundtrips() -> io::Result<()> {
        let v = Video::default();
        let layout = v.layout()?;
        assert!(layout.legend_plus && !layout.narrow_focus);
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
            assert!(
                config.legend_plus
                    && !config.narrow_focus
                    && config.eye_tracking
                    && config.openvr_gaze
            );
            assert_eq!(config.render, [5184, 5184]);
            assert_eq!(config.coded, [2176, u32::from(expected_height)]);
            assert_eq!(config.density, [1000, 400]);
            assert_eq!((config.preset, config.mbps, config.fps), (1, 600, 90));
        }
        Ok(())
    }

    #[test]
    fn migration_keeps_the_total_bitrate_and_retires_all_legacy_layouts() -> io::Result<()> {
        for (foveated, quad_views) in [(false, false), (true, true), (true, false)] {
            let mut stored = serde_json::json!({"foveated":foveated,"scale":115,"inner":87,"outer":42,"preset":3,"mbps":120});
            assert_eq!(
                Video::decode(&serde_json::to_vec(&stored)?)?,
                Video {
                    mbps: 120,
                    ..Video::default()
                }
            );
            stored["quad_views"] = quad_views.into();
            stored["eye_tracking"] = false.into();
            stored["openvr_gaze"] = false.into();
            stored["narrow_focus"] = true.into();
            stored["quad_rules"] = serde_json::json!([{"exe":"Game.exe","mode":"off"}]);
            for mbps in [10u16, 19, 20, 427, 500] {
                stored["mbps"] = mbps.into();
                assert_eq!(
                    Video::decode(&serde_json::to_vec(&stored)?)?,
                    Video {
                        mbps: mbps.max(20),
                        ..Video::default()
                    }
                );
                // Retired fields are stripped on disk only.
                assert!(serde_json::from_value::<Video>(stored.clone()).is_err());
            }
            for invalid in [0, 501] {
                stored["mbps"] = invalid.into();
                assert!(Video::decode(&serde_json::to_vec(&stored)?).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn older_aadt_saves_keep_legend_plus_and_their_link_budget() -> io::Result<()> {
        let expected = Video {
            mbps: 802,
            ..Video::default()
        };
        let mut old = serde_json::to_value(expected)?;
        old.as_object_mut().unwrap().remove("render_size");
        old.as_object_mut().unwrap().remove("sync_steamvr_resolution");
        old.as_object_mut().unwrap().remove("encoder");
        old.as_object_mut().unwrap().remove("codec");
        assert_eq!(Video::decode(&serde_json::to_vec(&old)?)?, expected);
        assert!(expected.sync_steamvr_resolution);
        old["sync_steamvr_resolution"] = false.into();
        let disabled = Video::decode(&serde_json::to_vec(&old)?)?;
        assert!(!disabled.sync_steamvr_resolution);
        assert_eq!(disabled.layout()?, expected.layout()?);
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
                outer,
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
            assert!(
                Video {
                    outer: 100 - outer,
                    ..video
                }
                .layout()
                .is_err()
            );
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
                foveated: false,
                ..v
            },
            Video { scale: 100, ..v },
            Video {
                render_size: 5183,
                ..v
            },
            Video {
                legend_plus: false,
                ..v
            },
            Video { inner: 99, ..v },
            Video { outer: 41, ..v },
            Video { preset: 2, ..v },
            Video { preset: 7, ..v },
            Video { mbps: 19, ..v },
            Video { mbps: 1001, ..v },
        ] {
            assert!(invalid.layout().is_err());
        }
    }
}
